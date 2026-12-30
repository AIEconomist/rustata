import { describe, expect, it } from "vitest";

import { crumbsOf, isAbsolutePath, parentDir, shortCrumbs } from "./paths";

describe("folders of the session", () => {
  it("tells an absolute path from one below the root", () => {
    for (const path of ["/", "/mnt/data", "D:/", "d:/paper", "//server/share", "//server/share/a"]) {
      expect(isAbsolutePath(path), path).toBe(true);
    }
    for (const path of [".", "", "proj", "proj/data", "~/x"]) {
      expect(isAbsolutePath(path), path).toBe(false);
    }
  });

  it("walks up to the root of a confined session and no further", () => {
    expect(parentDir("a/b/c")).toBe("a/b");
    expect(parentDir("a")).toBe(".");
    expect(parentDir(".")).toBeNull();
    expect(parentDir("")).toBeNull();
  });

  it("walks out of the root where the session reaches everything", () => {
    expect(parentDir("a", true)).toBe(".");
    expect(parentDir(".", true)).toBe("..");
    expect(parentDir("/mnt/data", true)).toBe("/mnt");
    expect(parentDir("/mnt", true)).toBe("/");
    expect(parentDir("/", true)).toBeNull();
    expect(parentDir("D:/paper/data", true)).toBe("D:/paper");
    expect(parentDir("D:/paper", true)).toBe("D:/");
    expect(parentDir("D:/", true)).toBeNull();
    expect(parentDir("//server/share/data", true)).toBe("//server/share");
    expect(parentDir("//server/share", true)).toBeNull();
  });

  it("names every folder on the way", () => {
    expect(crumbsOf(".")).toEqual([]);
    expect(crumbsOf("proj/data")).toEqual([
      { name: "proj", dir: "proj" },
      { name: "data", dir: "proj/data" },
    ]);
    expect(crumbsOf("/mnt/data")).toEqual([
      { name: "/", dir: "/" },
      { name: "mnt", dir: "/mnt" },
      { name: "data", dir: "/mnt/data" },
    ]);
    expect(crumbsOf("D:/paper")).toEqual([
      { name: "D:", dir: "D:/" },
      { name: "paper", dir: "D:/paper" },
    ]);
    expect(crumbsOf("//server/share/data")).toEqual([
      { name: "//server/share", dir: "//server/share" },
      { name: "data", dir: "//server/share/data" },
    ]);
  });

  it("leaves out the middle of a long way", () => {
    const names = (dir: string) => shortCrumbs(crumbsOf(dir)).map(({ name }) => name);
    expect(names("/Volumes/Data/paper")).toEqual(["/", "Volumes", "Data", "paper"]);
    expect(names("C:/Users/ann/Dropbox/paper/code")).toEqual(["C:", "…", "paper", "code"]);
    expect(shortCrumbs(crumbsOf("/a/b/c/d"))[1]).toEqual({ name: "…", dir: "/a/b" });
  });
});
