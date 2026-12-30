/**
 * Recognizes a script that reaches for the folders of a computer in the browser version, which has
 * none: `cd "C:\paper"`, `do "/Users/ann/main.do"`, `use "~/data.dta"`. The engine's message stays
 * as it is; it names the path, wherever in the script it came from.
 */

import type { StreamEntry } from "../state/store";

/** The ways the engine names the path of a file or folder it could not reach. */
const MESSAGES = [
  /^workspace root violation: cannot (?:read|write|use directory) (.+): it resolves outside the workspace root$/,
  /^unable to change to (.+)$/,
  /^file (.+?) (?:not found|could not be (?:opened|read|written))(?::|$)/,
  /^(?:failed to|could not) (?:read|write|create directory) (.+?): /,
];

/** In the browser a path that does not start with `/` is taken from its workspace. */
const IN_WORKSPACE = /^\/workspace\/(?:.*\/)?(?=(?:[A-Za-z]:|~)(?:\/|$))/;
/** `/workspace`, `/tmp` (of `tempfile`) and `/ado` are folders of the browser version itself. */
const ON_A_COMPUTER =
  /^(?:[A-Za-z]:(?:[\\/]|$)|~(?:\/|$)|\/(?!(?:workspace|tmp|ado)(?:\/|$)))/;

/** The path on a computer that stopped `entry` (`C:/paper`), or null when it was something else. */
export function hostPath(entry: Pick<StreamEntry, "status" | "message">): string | null {
  if (entry.status !== "error" || entry.message === null) return null;
  for (const pattern of MESSAGES) {
    const path = pattern.exec(entry.message)?.[1]?.replace(IN_WORKSPACE, "");
    if (path !== undefined) return ON_A_COMPUTER.test(path) ? path : null;
  }
  return null;
}
