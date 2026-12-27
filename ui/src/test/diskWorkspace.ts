/**
 * A workspace directory on disk for store tests. `files.write_do` and `files.read_do` of a
 * {@link SessionScript} really write and read its files, so a test can look at the bytes a
 * sequence of saves left behind instead of at what the replies said.
 */

import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

import { byteLength } from "../protocol/transport";
import type { DoFile, WriteResult } from "../protocol/types";
import { RpcFailure, type SessionScript } from "./session";

export class DiskWorkspace {
  readonly dir = mkdtempSync(join(tmpdir(), "rustata-ui-workspace-"));
  /** Every write that reached the disk, in the order it did. */
  readonly writes: Array<{ path: string; content: string }> = [];

  /** The file a do-file name stands for: `.do` is added to a name without it. */
  private locate(path: string): { name: string; file: string } {
    const name = path.endsWith(".do") ? path : `${path}.do`;
    if (name !== basename(name)) throw new RpcFailure(-32001, `${path} is outside the workspace`);
    return { name, file: join(this.dir, name) };
  }

  /** What `files.write_do` does: replace the file's bytes. */
  write(path: string, content: string): WriteResult {
    const { name, file } = this.locate(path);
    writeFileSync(file, content, "utf8");
    this.writes.push({ path: name, content });
    return { path: name, bytes: byteLength(content) };
  }

  /** What `files.read_do` does. */
  read(path: string): DoFile {
    const { name, file } = this.locate(path);
    if (!existsSync(file)) throw new RpcFailure(-32002, `file ${name} not found`, { rc: 601 });
    const content = readFileSync(file, "utf8");
    return { path: name, content, bytes: byteLength(content), lossy: false };
  }

  /** The bytes of a workspace file, as text. */
  text(path: string): string {
    return readFileSync(this.locate(path).file, "utf8");
  }

  /** Answer the do-file methods of `script` from this directory. */
  serve(script: SessionScript): this {
    script
      .on("files.write_do", (params) => this.write(String(params.path), String(params.content)))
      .on("files.read_do", (params) => this.read(String(params.path)));
    return this;
  }

  dispose(): void {
    rmSync(this.dir, { recursive: true, force: true });
  }
}
