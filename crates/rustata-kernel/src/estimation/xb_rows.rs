//! The linear prediction `x_i' b` of a fitted design, computed for a block of rows at a time.

use crate::dataset::{ColumnData, MAX_STATA_DOUBLE, StataDataset};
use crate::estimation::factor::{
    FittedColumnSpec, FittedComponent, FittedDesignSpec, PinnedRows, UnseenLevelPolicy,
};
use crate::runtime::expr::col_fill_packed_block;
use crate::session::SessionError;

/// Rows per block.
const BLOCK: usize = 512;

/// With more columns for factor levels a walk over the levels of each row is faster, which is what
/// [`FittedDesignSpec::pin_rows`] prepares.
const MAX_LEVEL_COLUMNS: usize = 32;

/// [`FittedDesignSpec::evaluate_xb`] (or [`FittedDesignSpec::evaluate_xb_asif`]) with
/// [`UnseenLevelPolicy::Zero`] for a loop over rows. It computes a block of rows when the loop
/// reaches it; designs that need more than reading numeric variables are evaluated row by row.
pub(crate) struct XbRows<'a> {
    design: &'a FittedDesignSpec,
    dataset: &'a StataDataset,
    beta: &'a [f64],
    apply_rules: bool,
    blocks: Option<Blocks<'a>>,
    _pinned: Option<PinnedRows<'a>>,
}

impl<'a> XbRows<'a> {
    pub(crate) fn new(
        design: &'a FittedDesignSpec,
        dataset: &'a StataDataset,
        beta: &'a [f64],
        apply_rules: bool,
    ) -> Self {
        let blocks = Blocks::new(design, dataset, beta, apply_rules);
        let _pinned = match blocks {
            Some(_) => None,
            None => design.pin_rows(dataset, beta),
        };
        Self {
            design,
            dataset,
            beta,
            apply_rules,
            blocks,
            _pinned,
        }
    }

    /// `x_i' b`, or `None` when it evaluates to missing.
    #[inline]
    pub(crate) fn get(&mut self, row: usize) -> Result<Option<f64>, SessionError> {
        let n_obs = self.dataset.n_obs();
        match &mut self.blocks {
            Some(blocks) if row < n_obs => Ok(blocks.get(row, n_obs)),
            _ if self.apply_rules => {
                let zero = UnseenLevelPolicy::Zero;
                self.design.evaluate_xb(self.dataset, row, self.beta, zero)
            }
            _ => {
                let zero = UnseenLevelPolicy::Zero;
                (self.design).evaluate_xb_asif(self.dataset, row, self.beta, zero)
            }
        }
    }
}

/// A column of the design: a product of variables, 0 where a factor variable has another level.
struct Term {
    /// The variables, by their place in [`Blocks::sources`].
    factors: Vec<usize>,
    levels: Vec<(usize, f64)>,
}

impl Term {
    /// `None` if a component is not a numeric variable of the data.
    fn new<'a>(
        column: &FittedColumnSpec,
        dataset: &'a StataDataset,
        sources: &mut Vec<&'a ColumnData>,
    ) -> Option<Self> {
        let mut slot_of = |name: &str| {
            let var = &dataset.variables()[dataset.variable_index(name)?];
            if !var.storage_type().is_numeric() {
                return None;
            }
            let data = var.data();
            let known = sources.iter().position(|&s| std::ptr::eq(s, data));
            Some(known.unwrap_or_else(|| {
                sources.push(data);
                sources.len() - 1
            }))
        };
        let mut term = Self {
            factors: Vec::new(),
            levels: Vec::new(),
        };
        for component in &column.components {
            match component {
                FittedComponent::Constant => {}
                FittedComponent::Continuous { var, .. } => term.factors.push(slot_of(var)?),
                FittedComponent::FactorLevel { var, level, .. } => {
                    let value = *level as f64;
                    if *level < 0 || value as i64 != *level {
                        return None;
                    }
                    term.levels.push((slot_of(var)?, value));
                }
            }
        }
        Some(term)
    }

    /// Writes the column for the rows of a block.
    fn write(&self, values: &[f64], out: &mut [f64]) {
        out.fill(1.0);
        for &slot in &self.factors {
            for (out, v) in out.iter_mut().zip(&values[slot * BLOCK..]) {
                *out *= v;
            }
        }
        for &(slot, level) in &self.levels {
            for (out, &v) in out.iter_mut().zip(&values[slot * BLOCK..]) {
                *out = if v == level { *out } else { 0.0 };
            }
        }
    }
}

struct Blocks<'a> {
    /// The variables of the design, each once.
    sources: Vec<&'a ColumnData>,
    /// The columns that are not omitted, in order, with their coefficients.
    terms: Vec<(Term, f64)>,
    /// The omitted columns with a prediction rule, and the value that keeps a row.
    rules: Vec<(Term, f32)>,
    /// The block in `xb` and `present`, `usize::MAX` before the first.
    block: usize,
    xb: [f64; BLOCK],
    /// False where the prediction is missing.
    present: [bool; BLOCK],
    /// The values of the variables in the block, [`BLOCK`] for each.
    values: Vec<f64>,
    column: [f64; BLOCK],
}

impl<'a> Blocks<'a> {
    fn new(
        design: &FittedDesignSpec,
        dataset: &'a StataDataset,
        beta: &[f64],
        apply_rules: bool,
    ) -> Option<Self> {
        // An omitted column adds `0 * b`: nothing if `b` is finite.
        if beta.len() != design.columns.len() || !beta.iter().all(|b| b.is_finite()) {
            return None;
        }
        let mut sources = Vec::new();
        let (mut terms, mut rules) = (Vec::new(), Vec::new());
        for (column, &b) in design.columns.iter().zip(beta) {
            // A missing value counts in an omitted column too, so its variables are read as well.
            let term = Term::new(column, dataset, &mut sources)?;
            if !column.is_omitted {
                terms.push((term, b));
            } else if apply_rules && column.drops_predicted_obs {
                rules.push((term, column.perfect_pred_kept_value as f32));
            }
        }
        let level_columns = terms.iter().filter(|(term, _)| !term.levels.is_empty());
        if level_columns.count() > MAX_LEVEL_COLUMNS {
            return None;
        }
        Some(Self {
            values: vec![0.0; sources.len() * BLOCK],
            sources,
            terms,
            rules,
            block: usize::MAX,
            xb: [0.0; BLOCK],
            present: [true; BLOCK],
            column: [0.0; BLOCK],
        })
    }

    #[inline]
    fn get(&mut self, row: usize, n_obs: usize) -> Option<f64> {
        if row / BLOCK != self.block {
            self.block = row / BLOCK;
            let start = self.block * BLOCK;
            self.fill(start, BLOCK.min(n_obs - start));
        }
        let i = row % BLOCK;
        self.present[i].then_some(self.xb[i])
    }

    fn fill(&mut self, start: usize, len: usize) {
        let (xb, present) = (&mut self.xb[..len], &mut self.present[..len]);
        let column = &mut self.column[..len];
        xb.fill(0.0);
        present.fill(true);
        for (source, values) in self.sources.iter().zip(self.values.chunks_exact_mut(BLOCK)) {
            col_fill_packed_block(source, start, &mut values[..len]);
            for (present, v) in present.iter_mut().zip(&*values) {
                // The codes of missing values are above the largest number.
                *present &= v.abs() <= MAX_STATA_DOUBLE;
            }
        }
        for (term, kept) in &self.rules {
            term.write(&self.values, column);
            for (present, x) in present.iter_mut().zip(&*column) {
                *present &= *x as f32 == *kept;
            }
        }
        for (term, b) in &self.terms {
            if let ([slot], []) = (term.factors.as_slice(), term.levels.as_slice()) {
                for (xb, x) in xb.iter_mut().zip(&self.values[slot * BLOCK..]) {
                    *xb += x * b;
                }
                continue;
            }
            term.write(&self.values, column);
            for (xb, x) in xb.iter_mut().zip(&*column) {
                *xb += x * b;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::estimation::result::EstimationResult;
    use crate::session::StataSession;

    /// All rows as the loop reads them, and one by one.
    fn check(session: &StataSession, est: &EstimationResult, blocks: bool) {
        let ds = session.dataset();
        for apply_rules in [true, false] {
            let mut rows = XbRows::new(&est.design, ds, &est.b, apply_rules);
            assert_eq!(rows.blocks.is_some(), blocks);
            let one = |row| {
                let zero = UnseenLevelPolicy::Zero;
                if apply_rules {
                    est.design.evaluate_xb(ds, row, &est.b, zero)
                } else {
                    est.design.evaluate_xb_asif(ds, row, &est.b, zero)
                }
            };
            // Every row, then some again in another order.
            let jumps = [0, ds.n_obs() - 1, 511, 512, 3];
            for row in (0..ds.n_obs()).chain(jumps) {
                let expected = one(row).unwrap().map(f64::to_bits);
                let found = rows.get(row).unwrap().map(f64::to_bits);
                assert_eq!(found, expected, "row {row}");
            }
            assert!(rows.get(ds.n_obs()).is_err());
        }
    }

    #[test]
    fn blocks_have_the_bits_of_single_rows() {
        let mut session = StataSession::new(".");
        session
            .run_script(
                "set obs 1300\nset seed 3\ngen double x = rnormal()\ngen float z = 1/(_n-400)\n\
                 gen byte g = mod(_n, 5)\ngen int h = mod(_n, 40)\ngen long w = _n\n\
                 gen y = x + z + g/3 + rnormal()\ngen byte d = y > 0\ngen byte p = g == 4\n\
                 replace d = 1 if p\nreplace x = .b in 700\nreplace h = . in 1290\n\
                 replace g = 9 in 520\nreplace g = 1 in 1\ngen t = _n\ntsset t\n",
            )
            .unwrap();
        for (command, blocks) in [
            ("regress y x", true),
            ("regress y x z w c.x#c.z, noconstant", true),
            ("regress y i.g##c.x i.g#c.w x", true),
            ("regress y ib3.g c.x#c.x o.z", true),
            ("logit d x p", true),
            ("logit d x i.g", true),
            ("probit d x i.g", true),
            ("regress y x i.h", false),
            ("regress y L.x x", false),
        ] {
            session.run_script(command).unwrap();
            session
                .run_script("recast float g\nreplace g = -1 in 5\nreplace g = 1.5 in 6\n")
                .unwrap();
            let est = session.active_estimation().unwrap().clone();
            check(&session, &est, blocks);
            session.run_script("replace g = 2 in 5/6\n").unwrap();
        }
    }
}
