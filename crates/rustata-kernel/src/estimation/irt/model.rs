//! The parameters of `irt 1pl`, and where each one stands in `e(b)`.

/// The name of the trait.
pub(super) const TRAIT: &str = "Theta";

/// The variable of `group()` and its levels in the sample.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Groups {
    pub var: String,
    pub levels: Vec<i64>,
}

impl Groups {
    /// The level at `at` the way it stands in the name of a parameter. The first one is the base, and
    /// has a parameter of its own.
    pub(super) fn term(&self, at: usize) -> String {
        let mark = if at == 0 { "bn" } else { "" };
        format!("{}{mark}.{}", self.levels[at], self.var)
    }
}

/// Items with the answers 0 and 1 that have one discrimination in common.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Model {
    pub items: Vec<String>,
    pub groups: Option<Groups>,
}

/// Where a number of `e(b)` comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Source {
    /// One of the numbers that the fit chooses.
    Free(usize),
    Fixed(f64),
}

/// The columns of `e(b)` for an item in one group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ItemColumns {
    pub slope: usize,
    pub intercept: usize,
}

/// The columns of `e(b)`. The fit chooses fewer numbers, in this order: the discrimination, the
/// intercept of each item, and the mean and the variance of each group after the first one, which has
/// mean 0 and variance 1.
#[derive(Debug, Clone)]
pub(super) struct Layout {
    pub names: Vec<(String, String)>,
    sources: Vec<Source>,
    /// For each group its items.
    pub items: Vec<Vec<ItemColumns>>,
    /// For each group the columns of its mean, which there is only with `group()`, and its variance.
    pub latents: Vec<(Option<usize>, usize)>,
    /// How many numbers the fit chooses.
    pub free: usize,
}

impl Model {
    pub(super) fn group_count(&self) -> usize {
        self.groups.as_ref().map_or(1, |groups| groups.levels.len())
    }

    pub(super) fn layout(&self) -> Layout {
        let (items, groups) = (self.items.len(), self.group_count());
        let mut layout = Layout {
            names: Vec::new(),
            sources: Vec::new(),
            items: vec![Vec::with_capacity(items); groups],
            latents: Vec::with_capacity(groups),
            free: 1 + items + 2 * (groups - 1),
        };
        for (i, item) in self.items.iter().enumerate() {
            let of_trait = (0..groups).map(|group| match &self.groups {
                None => TRAIT.to_string(),
                Some(own) => format!("{}#c.{TRAIT}", own.term(group)),
            });
            let slopes = layout.push_all(item, of_trait, |_| Source::Free(0));
            let constants = (0..groups).map(|group| match &self.groups {
                None => "_cons".to_string(),
                Some(own) => own.term(group),
            });
            let intercepts = layout.push_all(item, constants, |_| Source::Free(1 + i));
            for ((own, slope), intercept) in layout.items.iter_mut().zip(slopes).zip(intercepts) {
                own.push(ItemColumns { slope, intercept });
            }
        }
        // The mean has the place 0 among the numbers of a group, and the variance the place 1.
        let source = |group: usize, place: usize| match group.checked_sub(1) {
            None => Source::Fixed(place as f64),
            Some(other) => Source::Free(1 + items + 2 * other + place),
        };
        let Some(own) = &self.groups else {
            let name = std::iter::once(format!("var({TRAIT})"));
            let var = layout.push_all("/", name, |group| source(group, 1)).start;
            layout.latents.push((None, var));
            return layout;
        };
        let names = |what| (0..groups).map(move |at| format!("{what}({TRAIT})#{}", own.term(at)));
        let means = layout.push_all("/", names("mean"), |group| source(group, 0));
        let variances = layout.push_all("/", names("var"), |group| source(group, 1));
        layout.latents = means.map(Some).zip(variances).collect();
        layout
    }
}

impl Layout {
    /// Adds a column for each group, and returns these columns.
    fn push_all(
        &mut self,
        equation: &str,
        terms: impl Iterator<Item = String>,
        source: impl Fn(usize) -> Source,
    ) -> std::ops::Range<usize> {
        let first = self.names.len();
        for (group, term) in terms.enumerate() {
            self.names.push((equation.to_string(), term));
            self.sources.push(source(group));
        }
        first..self.names.len()
    }

    pub(super) fn all_of(&self, free: &[f64]) -> Vec<f64> {
        let value = |source: &Source| match *source {
            Source::Free(at) => free[at],
            Source::Fixed(value) => value,
        };
        self.sources.iter().map(value).collect()
    }

    /// The numbers that the fit chose, from `e(b)`.
    pub(super) fn free_of(&self, all: &[f64]) -> Vec<f64> {
        let mut free = vec![0.0; self.free];
        for (source, value) in self.sources.iter().zip(all) {
            if let Source::Free(at) = *source {
                free[at] = *value;
            }
        }
        free
    }

    pub(super) fn variance_of_all(&self, free: &[f64]) -> Vec<f64> {
        let cell = |row: &Source, col: &Source| match (row, col) {
            (Source::Free(row), Source::Free(col)) => free[row * self.free + col],
            _ => 0.0,
        };
        let rows = self.sources.iter();
        rows.flat_map(|row| self.sources.iter().map(move |col| cell(row, col)))
            .collect()
    }

    /// The length that a step of 1 in each number of the fit has in `e(b)`.
    pub(super) fn lengths(&self) -> Vec<f64> {
        let mut squares = vec![0.0; self.free];
        for source in &self.sources {
            if let Source::Free(at) = *source {
                squares[at] += 1.0;
            }
        }
        squares.into_iter().map(f64::sqrt).collect()
    }
}
