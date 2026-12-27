//! Embeds a source-CONTENT fingerprint of everything the `rustata-cli` binary is built from.
//!
//! The fingerprint is a SHA-256 manifest (`<sha256>  <workspace-relative path>` per file, sorted
//! by path) over:
//! - every file beneath `crates/rustata-cli/src`, `crates/rustata-kernel/src`,
//!   `crates/rustata-mata/src` (the kernel's Mata VM dependency),
//!   `crates/rustata-protocol/src` (the `serve` transport's protocol layer),
//!   `crates/rustata-wasm/vendor/fixreg-core/src` (the vendored fixed-effects solver) and
//!   `crates/rustata-wasm/vendor/private-gemm-x86/src` (the vendored matrix products of `faer`);
//! - the workspace `Cargo.toml`, `Cargo.lock` and `rust-toolchain.toml`;
//! - the manifests of those six crates, this build script and the one of `private-gemm-x86`.
//!
//! The release harness (`rustata-stata-test::report::bench`) recomputes the same manifest from
//! the live workspace bytes and compares it with the one embedded here (printed by the hidden
//! `rustata-cli __build-fingerprint` subcommand), so a source edit whose mtime was backdated still
//! fails the freshness check closed. The output is deterministic: no timestamps, no absolute
//! paths, sorted entries. SHA-256 is implemented inline so the build needs no extra dependency
//! (offline `--locked` builds are unaffected).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Workspace-relative directories whose every file is fingerprinted.
const SOURCE_DIRS: [&str; 6] = [
    "crates/rustata-cli/src",
    "crates/rustata-kernel/src",
    "crates/rustata-mata/src",
    "crates/rustata-protocol/src",
    "crates/rustata-wasm/vendor/fixreg-core/src",
    "crates/rustata-wasm/vendor/private-gemm-x86/src",
];

/// Workspace-relative individual files that feed the binary.
const SOURCE_FILES: [&str; 11] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "crates/rustata-cli/Cargo.toml",
    "crates/rustata-cli/build.rs",
    "crates/rustata-kernel/Cargo.toml",
    "crates/rustata-mata/Cargo.toml",
    "crates/rustata-protocol/Cargo.toml",
    "crates/rustata-wasm/vendor/fixreg-core/Cargo.toml",
    "crates/rustata-wasm/vendor/private-gemm-x86/Cargo.toml",
    "crates/rustata-wasm/vendor/private-gemm-x86/build.rs",
];

fn main() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let workspace = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crates/rustata-cli lives two levels below the workspace root")
        .to_path_buf();

    let mut files: Vec<String> = SOURCE_FILES.iter().map(|f| (*f).to_string()).collect();
    for dir in SOURCE_DIRS {
        // A directory entry makes cargo rescan the whole tree (added / removed files).
        println!("cargo:rerun-if-changed={}", workspace.join(dir).display());
        collect_files(&workspace, &workspace.join(dir), &mut files);
    }
    files.sort();
    files.dedup();

    let mut manifest = String::new();
    for rel in &files {
        let path = workspace.join(rel);
        println!("cargo:rerun-if-changed={}", path.display());
        let bytes = fs::read(&path).unwrap_or_else(|err| {
            panic!("build fingerprint: cannot read {}: {err}", path.display())
        });
        manifest.push_str(&hex(&sha256(&bytes)));
        manifest.push_str("  ");
        manifest.push_str(rel);
        manifest.push('\n');
    }
    let digest = hex(&sha256(manifest.as_bytes()));
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    // Cargo sets `PROFILE=release` for every custom profile inheriting `release`, so recover the
    // exact profile directory (`<target>[/<triple>]/<profile>/build/<pkg>-<hash>/out`) from
    // `OUT_DIR` when it follows Cargo's `build/<pkg>/out` layout.
    let profile = out_dir
        .ancestors()
        .nth(2)
        .and_then(|p| p.file_name())
        .filter(|name| *name == "build")
        .and_then(|_| out_dir.ancestors().nth(3))
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .unwrap_or_else(|| env::var("PROFILE").unwrap_or_default());
    let opt_level = env::var("OPT_LEVEL").unwrap_or_default();

    fs::write(out_dir.join("source_manifest.txt"), &manifest).expect("write source manifest");
    println!("cargo:rustc-env=RUSTATA_SOURCE_SHA256={digest}");
    println!("cargo:rustc-env=RUSTATA_BUILD_PROFILE={profile}");
    println!("cargo:rustc-env=RUSTATA_BUILD_OPT_LEVEL={opt_level}");
}

/// Every regular file beneath `dir`, as a `/`-separated path relative to `workspace`.
fn collect_files(workspace: &Path, dir: &Path, out: &mut Vec<String>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("build fingerprint: cannot list {}: {err}", dir.display()))
        .map(|entry| entry.expect("directory entry").path())
        .collect();
    entries.sort();
    for path in entries {
        let meta = fs::symlink_metadata(&path).expect("file metadata");
        if meta.is_dir() {
            collect_files(workspace, &path, out);
        } else {
            let rel = path
                .strip_prefix(workspace)
                .expect("beneath the workspace")
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push(rel);
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[usize::from(b >> 4)] as char);
        s.push(DIGITS[usize::from(b & 0x0f)] as char);
    }
    s
}

/// FIPS 180-4 SHA-256.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    let mut message = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ (!e & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, value) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(value);
        }
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}
