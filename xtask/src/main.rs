// SPDX-License-Identifier: GPL-3.0-or-later
//! Project tasks. Run with `cargo xtask <command>`.
#![forbid(unsafe_code)]

mod package;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::{env, fs};

use serde_json::Value;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "\
cargo xtask policy              fail if a library builds or links C, apart from the approved ones
cargo xtask icons               draw the icons again
cargo xtask originals <folder>  every icon at 2048 x 2048
cargo xtask app                 Mcaster1PodBooth.app in dist/, for this Mac only: not notarized

Signed installers of the present commit, into dist/:
cargo xtask mac                 DMG and PKG for Apple silicon and Intel, notarized
cargo xtask windows             setup program, signed with the YubiKey: asks for its PIN
cargo xtask linux               package for Debian and Ubuntu, built and signed on mc1desktop
cargo xtask deb                 only the package, unsigned; runs on Linux";

const TARGETS: [&str; 4] = ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"];

/// What builds or finds libraries in other languages.
const BUILDERS: [&str; 8] = ["cc", "cmake", "pkg-config", "bindgen", "nasm-rs", "system-deps", "vcpkg", "autotools"];

/// Why each is fine. Interfaces of the system are allowed by docs/REQUIREMENTS.md; anything else needs Dave's approval.
const APPROVED: [(&str, &str); 6] = [
    ("ring", "encryption for HTTPS and SSH, approved by Dave on 2026-12-29"),
    ("khronos-egl", "graphics: finds the system's own library, contains no C"),
    ("alsa-sys", "sound on Linux: the system's own interface"),
    ("wayland-sys", "windows on Linux: the system's own interface"),
    ("x11-dl", "windows on Linux: the system's own interface"),
    ("wayland-backend", "windows on Linux: the system's own interface"),
];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["policy"] => policy(),
        ["icons"] => draw("icons", &root().join("crates/app/assets")),
        ["originals", to] => draw("originals", Path::new(to)),
        ["app"] => app(),
        ["mac"] => package::mac(),
        ["windows"] => package::windows(),
        ["linux"] => package::linux(),
        ["deb"] => package::deb(),
        ["sign-one", certificate, file] => package::sign_one(certificate, file),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().map(Path::to_owned).unwrap_or_default()
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.current_dir(root()).status()?;
    if status.success() { Ok(()) } else { Err(format!("{command:?} failed").into()) }
}

fn draw(what: &str, to: &Path) -> Result<()> {
    run(Command::new("cargo").args(["run", "--release", "-p", "podbooth-scene", "--example", "draw", "--", what]).arg(to))
}

/// Looks at everything that goes into the app, on every system it is for.
fn policy() -> Result<()> {
    let mut found: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut count = BTreeSet::new();
    for target in TARGETS {
        let out = Command::new("cargo")
            .args(["metadata", "--format-version", "1", "--filter-platform", target])
            .current_dir(root())
            .output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into());
        }
        let all: Value = serde_json::from_slice(&out.stdout)?;
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let names: BTreeMap<String, String> = list(&all["packages"]).iter().map(|p| (text(&p["id"]), text(&p["name"]))).collect();
        let nodes: BTreeMap<String, Value> = list(&all["resolve"]["nodes"]).into_iter().map(|n| (text(&n["id"]), n)).collect();
        // From the app on, leaving out what only tests need.
        let mut open: Vec<String> = names.iter().filter(|(_, n)| *n == "podbooth-app").map(|(id, _)| id.clone()).collect();
        let mut seen: BTreeSet<String> = open.iter().cloned().collect();
        while let Some(id) = open.pop() {
            let name = names.get(&id).cloned().unwrap_or_default();
            count.insert(name.clone());
            let Some(node) = nodes.get(&id) else { continue };
            for dep in list(&node["deps"]) {
                let to = text(&dep["pkg"]);
                let kinds = list(&dep["dep_kinds"]);
                if kinds.iter().all(|k| k["kind"] == "dev") {
                    continue;
                }
                let builder = names.get(&to).is_some_and(|n| BUILDERS.contains(&n.as_str()));
                if builder && !BUILDERS.contains(&name.as_str()) {
                    found.entry(name.clone()).or_default().insert(target);
                }
                if seen.insert(to.clone()) {
                    open.push(to);
                }
            }
        }
    }
    let mut bad = Vec::new();
    for (name, targets) in &found {
        match APPROVED.iter().find(|(n, _)| n == name) {
            Some((_, why)) => println!("allowed   {name}: {why}"),
            None => bad.push(format!("NOT RUST  {name}, on {}", targets.iter().copied().collect::<Vec<_>>().join(", "))),
        }
    }
    if !bad.is_empty() {
        return Err(bad.join("\n").into());
    }
    println!("{} packages checked: everything else is Rust", count.len());
    Ok(())
}

fn app() -> Result<()> {
    run(Command::new("cargo").args(["build", "--release", "-p", "podbooth-app"]))?;
    let app = root().join("dist/Mcaster1PodBooth.app");
    bundle(&root().join("target/release/mcaster1podbooth"), &app)?;
    run(Command::new("codesign").args(["--force", "--sign", "-"]).arg(&app))?;
    println!("{}", app.display());
    Ok(())
}

/// The app as macOS wants it, not signed yet.
fn bundle(program: &Path, bundle: &Path) -> Result<()> {
    let contents = bundle.join("Contents");
    if bundle.exists() {
        fs::remove_dir_all(bundle)?;
    }
    fs::create_dir_all(contents.join("MacOS"))?;
    fs::create_dir_all(contents.join("Resources"))?;
    fs::copy(program, contents.join("MacOS/mcaster1podbooth"))?;
    fs::copy(root().join("crates/app/assets/app.icns"), contents.join("Resources/app.icns"))?;
    // Apple wants numbers only.
    let version = env!("CARGO_PKG_VERSION").split('-').next().unwrap_or_default();
    let keys = [
        ("CFBundleName", "Mcaster1PodBooth"),
        ("CFBundleDisplayName", "Mcaster1PodBooth"),
        ("CFBundleIdentifier", "com.mcaster1.podbooth"),
        ("CFBundleExecutable", "mcaster1podbooth"),
        ("CFBundleIconFile", "app"),
        ("CFBundlePackageType", "APPL"),
        ("CFBundleShortVersionString", version),
        ("CFBundleVersion", version),
        ("LSMinimumSystemVersion", "13.0"),
        ("LSApplicationCategoryType", "public.app-category.music"),
        ("NSHumanReadableCopyright", "© 2026 David St. John. GPL-3.0-or-later"),
        ("NSMicrophoneUsageDescription", "PodBooth records your podcast with the microphone you choose."),
        ("NSCameraUsageDescription", "PodBooth records your podcast with the cameras you switch on."),
        (
            "NSLocalNetworkUsageDescription",
            "PodBooth looks for TVs that can show your teleprompter, and for other PodBooths that do a show with you.",
        ),
    ];
    let mut plist = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n",
    );
    for (key, value) in keys {
        plist += &format!("  <key>{key}</key><string>{value}</string>\n");
    }
    // What the search for TVs may listen to.
    plist += "  <key>NSBonjourServices</key><array><string>_airplay._tcp</string><string>_podcasternet._tcp</string></array>\n";
    plist += "  <key>NSCameraUseContinuityCameraDeviceType</key><true/>\n";
    plist += "  <key>NSHighResolutionCapable</key><true/>\n</dict>\n</plist>\n";
    fs::write(contents.join("Info.plist"), plist)?;
    Ok(())
}
