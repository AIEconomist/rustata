/**
 * Folders as the session names them: relative to its root (`.` is the root itself), or absolute
 * with `/` on every system. Only the desktop app's session leads out of its root.
 */

/** The part of an absolute path that has no folder above it: `/`, `D:/` or `//server/share`. */
const DRIVE = /^(?:\/\/[^/]+\/[^/]+|[A-Za-z]:\/|\/)/;

function split(dir: string): { drive: string; names: string[] } {
  const drive = DRIVE.exec(dir)?.[0] ?? "";
  const names = dir.slice(drive.length).split("/").filter((name) => name !== "" && name !== ".");
  return { drive, names };
}

function join(drive: string, names: string[]): string {
  const rest = names.join("/");
  if (rest === "") return drive === "" ? "." : drive;
  return drive === "" || drive.endsWith("/") ? drive + rest : `${drive}/${rest}`;
}

export function isAbsolutePath(path: string): boolean {
  return DRIVE.test(path);
}

/**
 * The folder above `dir`, or null when there is none. Above the root there is one only for a
 * session that `reachesEverything`; the session knows its name.
 */
export function parentDir(dir: string, reachesEverything = false): string | null {
  const { drive, names } = split(dir);
  if (names.length === 0) return drive === "" && reachesEverything ? ".." : null;
  return join(drive, names.slice(0, -1));
}

export interface Crumb {
  name: string;
  dir: string;
}

/**
 * `crumbs` for a narrow line: of a long path the outermost folder and the last two, with one `…`
 * between them that leads to the folder above those two.
 */
export function shortCrumbs(crumbs: Crumb[]): Crumb[] {
  if (crumbs.length <= 4) return crumbs;
  return [crumbs[0], { name: "…", dir: crumbs[crumbs.length - 3].dir }, ...crumbs.slice(-2)];
}

/** The folders on the way to `dir`, outermost first. The session's root is not one of them. */
export function crumbsOf(dir: string): Crumb[] {
  const { drive, names } = split(dir);
  const crumbs = names.map((name, index) => ({ name, dir: join(drive, names.slice(0, index + 1)) }));
  if (drive !== "") crumbs.unshift({ name: drive.replace(/(.)\/$/, "$1"), dir: drive });
  return crumbs;
}
