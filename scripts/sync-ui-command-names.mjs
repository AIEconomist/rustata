#!/usr/bin/env node
// Lists the public command names that the workbench may put in a usage report. The workbench
// reports any other word as "other", because it can be a variable or a user's own program.
//
// node scripts/sync-ui-command-names.mjs --engine-list <commands.generated.json>
// (a file of the website's repository)
//
// Three public sources, and only names from them, never the contents of an .ado file:
// - the list that the website makes from the engine and Stata's manuals;
// - the file names in the public index of SSC, the archive of Stata add-ons;
// - the names below.
// Never add names seen in users' do-files or in replication packages.
import { readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { setTimeout as sleep } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";

const file = fileURLToPath(new URL("../ui/src/data/commandNames.generated.json", import.meta.url));
// The server has no working https. Read the diff before you commit a new list.
const SSC = "http://fmwww.bc.edu/repec/bocode/";
const NAME = /^[a-z_][a-z0-9_]{0,31}$/;

// Official commands that the engine's list lacks: words in the public index of Stata's manuals, and
// older commands, that Stata's `unabcmd` knows. It does not answer for `end`, part of the language.
const OFFICIAL = `
adjust archlm arimasoc bayesboot bayesfcast bayesvarstable bgodfrey bicplot binreg bprobit brier by
bysort cabiplot caprojection cat categraph cfprobit cfregress changeeol chdir chelp class clist
cnreg coefpath conren cox cp cvplot docx2epub docx2html docx2markdown docx2txt dsge dsgenl durbina
dvech dwstat dyngen end ereg eteffects fc findit finportfolio finregress finreturns finsummarize
finvalrisk flist fmm fracgen fracpoly fracpred freddescribe fredsearch gamma gencohort glogit
gompertz gprobit gr_set greigen h2omlest h2omlestat h2omlexplore h2omlgof h2omlgraph
h2omlpostestframe h2omlselect h2omltree hadimvo haver hettest hotelling icc icd impute imtest ir iri
ivlpirf kapwgt ksm ktau latebalance lateffects lateoverlap lcstats leverage lfit llogistic lmbuild
lnormal logrank lookup lstat makespline man markin matcproc mcaplot mcaprojection mdsconfig
mdsshepard memory mkf move ovtest palette parse pdf2txt personal print quadchk renpfix reri rocplot
rwgen sampsi sbcusum sbknown sbsingle score smooth snapspan sqrtlasso st stintcoxnp stintphplot
stpower sttocc sttoct svydescribe svymarkout szroeter tabdisp teoverlap transmap treatreg varfcast
varirf varmanager varwle vce version vif weibull whelp xthausman xthdidfracreg xthdidlogit
xthdidpoisson xtmepoisson xtswitchdid xtvarsoc
`;

// Add-ons that their authors publish on their own sites or in the Stata Journal.
const ADDONS = `
baselinetable binscatter2 binsglm binslogit binsprobit binspwc binsqreg binsreg binsregselect
binstest cgmlogit cgmreg clustersampsi csdid2 fect felsdvreg github ivqte kdbwselect kdrobust
lpbwselect lprobust marginscontplot multe ols_spatial_hac polychoric rdmc rdmcplot rdmde rdms rdpow
rdrandinf rdrbounds rdsampsi rdsensitivity rdwinselect reclink2 rifreg rivtest scdata scdatamulti
scest scpi scplot scplotmulti spatdiag spatgsa spatlsa spatreg spatwmat stnd_address stnd_compname
synth_runner x_ols
`;

// Short forms that the engine's list does not spell out. `br:owse` stands for br, bro, brow and
// brows; `sw=stepwise` for sw alone. Stata's `unabcmd` knows all of them but two kinds: browse, edit
// and doedit need its windows, and only Rustata accepts the last line.
const SHORT = `
_est:imates _ms_findomitte:d _ret:urn an:ova ap:pend be:ep bys:ort ch:elp cl:ist cnr:eg cons:traint
cret:urn dec:ode en:code est:imates etreg:ress e:xit filef:ilter fl:ist fore:cast h:elp inf:ile
inp:ut insh:eet lo:okup mano:va mlmatbys:um mor:e mov:e on:eway ou:tfile outs:heet par:se plug:in
pr:ogram q:uery se:t stcrr:eg stcurv:e tabd:isp tempfil:e te:st tob:it trans:late ty:pe whic:h
wh:ile xsh:ell
bmacoefsamp=bmacoefsample bmareg=bmaregress boot=bootstrap bs=bootstrap bstrap=bootstrap clog=clogit
clogi=clogit cutil=classutil datasig=datasignature didreg=didregress finport=finportfolio
finreg=finregress finreturn=finreturns finsumm=finsummarize gsbound=gsbounds h2omlgr=h2omlgraph
h2omlsel=h2omlselect hdidreg=hdidregress heckprob=heckprobit hetprob=hetprobit hetreg=hetregress
hotel=hotelling icd10p=icd10pcs icd10pc=icd10pcs jknife=jackknife llogist=llogistic m=mata
margin=margins scree=screeplot simul=simulate stdes=stdescribe stpow=stpower stpowe=stpower
svydes=svydescribe sw=stepwise tset=tsset wildboot=wildbootstrap xtclog=xtcloglog
xtdidreg=xtdidregress xthaus=xthausman xthdidreg=xthdidregress xtpois=xtpoisson
br:owse ed:it doed:it
exp:ort heckprobi=heckprobit imp:ort sep:arate ver:sion
`;

const words = (text) => text.trim().split(/\s+/);
function require(ok, message) {
  if (!ok) throw Error(message);
}

/** The .ado files in SSC's index. Files that start with "_" are parts of commands, not commands. */
async function sscNames() {
  const names = [];
  for (const letter of "abcdefghijklmnopqrstuvwxyz") {
    const response = await fetch(SSC + letter + "/", { signal: AbortSignal.timeout(120_000) });
    require(response.ok, "SSC answered " + response.status + " for " + letter);
    const page = await response.text();
    require(
      page.includes("<title>Index of /repec/bocode/" + letter + "</title>") &&
        page.trimEnd().endsWith("</html>"),
      "SSC's index is incomplete for " + letter,
    );
    const found = [...page.matchAll(/href="([a-z][a-z0-9_]*)\.ado"/gi)].map((m) => m[1].toLowerCase());
    require(found.length > 0, "No names in SSC's index for " + letter);
    names.push(...found.filter((name) => NAME.test(name)));
    await sleep(1_500);
  }
  return names;
}

const { values } = parseArgs({ options: { "engine-list": { type: "string" } } });
require(values["engine-list"], "Expected --engine-list");
const engine = JSON.parse(readFileSync(values["engine-list"], "utf8"));
require(
  engine.schemaVersion === 1 && engine.commands && engine.aliases && engine.missing,
  "Unknown format of the engine's list",
);

const fullNames = new Map(Object.entries(engine.aliases));
for (const entry of words(SHORT)) {
  const [, stem, mark, rest] = /^(\w+)([:=])(\w+)$/.exec(entry);
  const full = mark === "=" ? rest : stem + rest;
  const shorts = mark === "=" ? [stem] : Array.from(rest, (_, i) => stem + rest.slice(0, i));
  for (const short of shorts) {
    require((fullNames.get(short) ?? full) === full, "Two full names for " + short);
    fullNames.set(short, full);
  }
}
const names = new Set([
  ...engine.commands,
  ...engine.missing,
  ...words(OFFICIAL),
  ...words(ADDONS),
  ...(await sscNames()),
]);
for (const short of fullNames.keys()) names.delete(short);
for (const [short, full] of fullNames) {
  require(names.has(full), "No such command: " + full + " for " + short);
}
for (const name of [...names, ...fullNames.keys()]) require(NAME.test(name), "Not a name: " + name);

const temp = file + "." + process.pid + ".tmp";
try {
  const next = {
    date: new Date().toISOString().slice(0, 10),
    fullNames: Object.fromEntries([...fullNames].sort(([a], [b]) => (a < b ? -1 : 1))),
    names: [...names].sort(),
  };
  writeFileSync(temp, JSON.stringify(next, null, 1) + "\n", { flag: "wx", flush: true });
  renameSync(temp, file);
} finally {
  rmSync(temp, { force: true });
}
console.log(names.size + " names, " + fullNames.size + " short forms");
