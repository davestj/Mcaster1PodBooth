// SPDX-License-Identifier: GPL-3.0-or-later
//! Signed installers for every system, into dist/. All are made from the same commit.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs};

use crate::{Result, bundle, root, run};

const NAME: &str = "Mcaster1PodBooth";
const PACKAGE: &str = "mcaster1podbooth";
const ID: &str = "com.mcaster1.podbooth";
const SITE: &str = "https://mcaster1.com/mcaster1podbooth/";
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Holds the keys that sign for Linux, and builds the package.
const LINUX: &str = "mc1desktop";
const THERE: &str = "podbooth-build";

fn dist() -> Result<PathBuf> {
    let dist = root().join("dist");
    fs::create_dir_all(&dist)?;
    Ok(dist)
}

fn number() -> &'static str {
    VERSION.split('-').next().unwrap_or_default()
}

fn output(command: &mut Command) -> Result<String> {
    let done = command.current_dir(root()).stderr(Stdio::inherit()).output()?;
    if !done.status.success() {
        return Err(format!("{} failed", command.get_program().to_string_lossy()).into());
    }
    Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned())
}

/// Everything that is released comes from a commit.
fn committed() -> Result<()> {
    match output(Command::new("git").args(["status", "--porcelain"]))?.as_str() {
        "" => Ok(()),
        changes => Err(format!("these changes aren't committed:\n{changes}").into()),
    }
}

/// An empty folder for the work.
fn fresh(name: &str) -> Result<PathBuf> {
    let folder = dist()?.join("work").join(name);
    if folder.exists() {
        fs::remove_dir_all(&folder)?;
    }
    fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// FILE.sha256 beside it: the website offers nothing without one.
fn checksum(file: &Path) -> Result<()> {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let sum = output(Command::new("shasum").args(["-a", "256"]).arg(file))?;
    let sum = sum.split_whitespace().next().ok_or("no checksum")?;
    fs::write(file.with_file_name(format!("{name}.sha256")), format!("{sum}  {name}\n"))?;
    println!("{sum}  {name}");
    Ok(())
}

fn identity(kind: &str) -> Result<String> {
    let all = output(Command::new("security").args(["find-identity", "-v"]))?;
    let found = all.split('"').find(|part| part.starts_with(kind)).ok_or(format!("no {kind} certificate in the keychain"))?;
    Ok(found.to_owned())
}

fn notarize(file: &Path) -> Result<()> {
    let profile = env::var("MC1_NOTARY_PROFILE").unwrap_or_else(|_| "Mcaster1".to_owned());
    let tool = || {
        let mut tool = Command::new("xcrun");
        tool.arg("notarytool");
        tool
    };
    let answer = output(tool().arg("submit").arg(file).args(["--keychain-profile", &profile, "--wait"]))?;
    if answer.contains("status: Accepted") {
        println!("notarized: {}", file.display());
        return Ok(());
    }
    if let Some(id) = answer.lines().find_map(|l| l.trim().strip_prefix("id: ")) {
        run(tool().args(["log", id, "--keychain-profile", &profile]))?;
    }
    Err(format!("Apple refused {}:\n{answer}", file.display()).into())
}

fn staple(file: &Path) -> Result<()> {
    run(Command::new("xcrun").args(["stapler", "staple", "-q"]).arg(file))
}

/// One app for Apple silicon and Intel, as DMG and PKG, signed and notarized.
pub fn mac() -> Result<()> {
    committed()?;
    let (app_key, package_key) = (identity("Developer ID Application")?, identity("Developer ID Installer")?);
    let work = fresh("macos")?;
    let targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"];
    for target in targets {
        run(Command::new("cargo").args(["build", "--release", "--locked", "-p", "podbooth-app", "--target", target]))?;
    }
    let both = work.join("universal");
    let built = targets.map(|t| root().join("target").join(t).join("release").join(PACKAGE));
    run(Command::new("lipo").arg("-create").args(built).arg("-output").arg(&both))?;
    let folder = work.join("app");
    let app = folder.join(format!("{NAME}.app"));
    bundle(&both, &app)?;
    let sign = |file: &Path, more: &[&str]| {
        run(Command::new("codesign").args(["--force", "--timestamp", "--sign", &app_key]).args(more).arg(file))
    };
    sign(&app, &["--options", "runtime", "--entitlements", "packaging/macos/entitlements.plist"])?;
    run(Command::new("codesign").args(["--verify", "--deep", "--strict"]).arg(&app))?;
    let zip = work.join("app.zip");
    run(Command::new("ditto").args(["-c", "-k", "--keepParent"]).arg(&app).arg(&zip))?;
    notarize(&zip)?;
    staple(&app)?;

    let out =
        |ending: &str| Ok::<_, Box<dyn std::error::Error>>(dist()?.join(format!("{NAME}-{VERSION}-macOS-universal.{ending}")));
    let (dmg, pkg) = (out("dmg")?, out("pkg")?);
    let image = work.join("dmg");
    fs::create_dir_all(&image)?;
    run(Command::new("ditto").arg(&app).arg(image.join(format!("{NAME}.app"))))?;
    run(Command::new("ln").args(["-s", "/Applications"]).arg(image.join("Applications")))?;
    fs::copy(root().join("LICENSE"), image.join("License.txt"))?;
    run(Command::new("hdiutil")
        .args([
            "create",
            "-quiet",
            "-ov",
            "-volname",
            &format!("{NAME} {VERSION}"),
            "-fs",
            "HFS+",
            "-format",
            "UDZO",
            "-srcfolder",
        ])
        .arg(&image)
        .arg(&dmg))?;
    sign(&dmg, &[])?;

    let parts = work.join("parts.plist");
    run(Command::new("pkgbuild").args(["--quiet", "--analyze", "--root"]).arg(&folder).arg(&parts))?;
    // Always into Applications, not over a copy found somewhere else.
    run(Command::new("plutil").args(["-replace", "0.BundleIsRelocatable", "-bool", "NO"]).arg(&parts))?;
    let inner = work.join("pkg");
    fs::create_dir_all(&inner)?;
    fs::copy(root().join("LICENSE"), inner.join("License.txt"))?;
    let id = format!("{ID}.pkg");
    run(Command::new("pkgbuild")
        .args(["--quiet", "--install-location", "/Applications", "--identifier", &id, "--version", number(), "--scripts"])
        .arg(root().join("packaging/macos/scripts"))
        .arg("--root")
        .arg(&folder)
        .arg("--component-plist")
        .arg(&parts)
        .arg(inner.join("app.pkg")))?;
    let about = work.join("distribution.xml");
    fs::write(
        &about,
        format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
    <title>{NAME} {VERSION}</title>
    <license file="License.txt"/>
    <options customize="never" require-scripts="false" hostArchitectures="arm64,x86_64"/>
    <domains enable_localSystem="true"/>
    <volume-check><allowed-os-versions><os-version min="13.0"/></allowed-os-versions></volume-check>
    <choices-outline><line choice="default"/></choices-outline>
    <choice id="default" title="{NAME}"><pkg-ref id="{id}"/></choice>
    <pkg-ref id="{id}" version="{}">app.pkg</pkg-ref>
</installer-gui-script>
"#,
            number()
        ),
    )?;
    let folders = |c: &mut Command| {
        c.arg("--distribution").arg(&about).arg("--package-path").arg(&inner).arg("--resources").arg(&inner);
    };
    let mut build = Command::new("productbuild");
    build.arg("--quiet");
    folders(&mut build);
    run(build.args(["--timestamp", "--sign", &package_key]).arg(&pkg))?;
    for file in [&dmg, &pkg] {
        notarize(file)?;
        staple(file)?;
        checksum(file)?;
    }
    Ok(())
}

/// Built here for Windows and signed with the certificate on the YubiKey (PIV slot 9A). A window asks for the PIN.
pub fn windows() -> Result<()> {
    committed()?;
    let work = fresh("windows")?;
    let target = "x86_64-pc-windows-gnu";
    // The icon and the words that Windows shows about the file.
    let comma = format!("{},0", number().replace('.', ","));
    fs::write(
        work.join("app.rc"),
        format!(
            "1 ICON \"{}\"\n1 VERSIONINFO\nFILEVERSION {comma}\nPRODUCTVERSION {comma}\nBEGIN\n BLOCK \"StringFileInfo\"\n BEGIN\n  \
             BLOCK \"040904B0\"\n  BEGIN\n   VALUE \"CompanyName\", \"Mcaster1\"\n   VALUE \"FileDescription\", \"{NAME}\"\n   \
             VALUE \"FileVersion\", \"{VERSION}\"\n   VALUE \"ProductName\", \"{NAME}\"\n   VALUE \"ProductVersion\", \"{VERSION}\"\n   \
             VALUE \"LegalCopyright\", \"Copyright 2026 David St. John. GPL-3.0-or-later.\"\n  END\n END\n \
             BLOCK \"VarFileInfo\"\n BEGIN\n  VALUE \"Translation\", 0x409, 1200\n END\nEND\n",
            root().join("packaging/windows/app.ico").display()
        ),
    )?;
    let resource = work.join("app.o");
    run(Command::new("x86_64-w64-mingw32-windres").arg(work.join("app.rc")).arg(&resource))?;
    run(Command::new("cargo")
        .args(["rustc", "--release", "--locked", "-p", "podbooth-app", "--target", target, "--", "-C"])
        .arg(format!("link-arg={}", resource.display())))?;
    let app = work.join("app");
    fs::create_dir_all(&app)?;
    let program = app.join(format!("{NAME}.exe"));
    fs::copy(root().join("target").join(target).join("release").join(format!("{PACKAGE}.exe")), &program)?;
    fs::copy(root().join("LICENSE"), app.join("LICENSE.txt"))?;
    // Only what every Windows has. The compiler's own libraries must be inside.
    let needs = output(Command::new("x86_64-w64-mingw32-objdump").arg("-p").arg(&program))?;
    let own = needs.lines().filter_map(|l| l.trim().strip_prefix("DLL Name: "));
    if let Some(bad) =
        own.map(str::to_lowercase).find(|l| ["libgcc", "libstdc", "libwinpthread"].iter().any(|b| l.starts_with(b)))
    {
        return Err(format!("the program needs {bad}, which Windows doesn't have").into());
    }

    let info = output(Command::new("ykman").args(["piv", "info"]))?;
    if !info.lines().any(|l| l.contains("PIN tries remaining") && l.contains("3/3")) {
        return Err("the YubiKey isn't there, or not all 3 PIN tries are left. Enter the right PIN elsewhere first".into());
    }
    // As a file: under the same id the key also has Yubico's own, which osslsigncode would prefer.
    let certificate = work.join("own.pem");
    run(Command::new("ykman").args(["piv", "certificates", "export", "9a"]).arg(&certificate).stderr(Stdio::null()))?;
    let ask = format!(
        "text returned of (display dialog \"PIN of the YubiKey, to sign {NAME} {VERSION} for Windows. If the key blinks after \
         this, touch it.\" default answer \"\" with hidden answer with title \"{NAME}\")"
    );
    let pin = output(Command::new("osascript").args(["-e", &ask]))?;
    if pin.is_empty() {
        return Err("no PIN, nothing signed".into());
    }
    let login = Command::new("pkcs11-tool")
        .args(["--module", &module()?, "--login", "--pin", "env:PIN", "--list-objects", "--type", "privkey"])
        .env("PIN", &pin)
        .output()?;
    if !login.status.success() {
        return Err("that PIN is wrong; one try is used up. Nothing signed".into());
    }
    sign_file(&program, &certificate, &pin)?;
    let out = dist()?.join(format!("{NAME}-{VERSION}-Windows-x64-Setup.exe"));
    // makensis runs the first one for the uninstaller. The PIN is only passed on to it, never written.
    run(Command::new("makensis")
        .args(["-V2", "-WX"])
        .arg(format!("-DSIGN={} sign-one {}", env::current_exe()?.display(), certificate.display()))
        .arg(format!("-DVERSION={VERSION}"))
        .arg(format!("-DNUMBER={}", number()))
        .arg(format!("-DAPP={}", app.display()))
        .arg(format!("-DOUT={}", out.display()))
        .arg("packaging/windows/installer.nsi")
        .env("PODBOOTH_PIN", &pin))?;
    sign_file(&out, &certificate, &pin)?;
    checksum(&out)
}

fn module() -> Result<String> {
    Ok(format!("{}/lib/libykcs11.dylib", output(Command::new("brew").arg("--prefix"))?))
}

/// What makensis calls for the uninstaller.
pub fn sign_one(certificate: &str, file: &str) -> Result<()> {
    sign_file(Path::new(file), Path::new(certificate), &env::var("PODBOOTH_PIN")?)
}

fn sign_file(file: &Path, certificate: &Path, pin: &str) -> Result<()> {
    let signed = file.with_extension("signed");
    let between = root().join("packaging/windows/ssl.com-codesigning-ecc-r2.pem");
    let mut tool = Command::new("osslsigncode")
        .args(["sign", "-pkcs11module", &module()?, "-key", "pkcs11:id=%01;type=private", "-certs"])
        .arg(certificate)
        .arg("-ac")
        .arg(&between)
        // The PIN goes through standard input: osslsigncode does not reliably read it any other way.
        .args(["-readpass", "-", "-h", "sha256", "-n", NAME, "-i", SITE, "-ts", "http://ts.ssl.com", "-in"])
        .arg(file)
        .arg("-out")
        .arg(&signed)
        // Where osslsigncode finds libp11.
        .env("OPENSSL_MODULES", format!("{}/lib/ossl-modules", output(Command::new("brew").arg("--prefix"))?))
        .stdin(Stdio::piped())
        .spawn()?;
    tool.stdin.take().ok_or("osslsigncode takes no PIN")?.write_all(pin.as_bytes())?;
    if !tool.wait()?.success() {
        return Err(format!("{} could not be signed", file.display()).into());
    }
    let roots = "/etc/ssl/cert.pem";
    let verified =
        Command::new("osslsigncode").args(["verify", "-CAfile", roots, "-TSA-CAfile", roots, "-in"]).arg(&signed).output()?;
    if !verified.status.success() {
        return Err(
            format!("the signature of {} isn't valid:\n{}", file.display(), String::from_utf8_lossy(&verified.stdout)).into()
        );
    }
    fs::rename(&signed, file)?;
    println!("signed: {}", file.display());
    Ok(())
}

/// Sends this commit to the Linux server, builds the package there, signs it with Mcaster1's keys, which stay there, and
/// brings it back.
pub fn linux() -> Result<()> {
    committed()?;
    let tar = Command::new("git").args(["archive", "HEAD"]).current_dir(root()).stdout(Stdio::piped()).spawn()?;
    // The folder `target` stays, so that the next build is quick. The server has other work, so this one is nice to it.
    let there = format!(
        "set -e; mkdir -p ~/{THERE}/source; cd ~/{THERE}/source; find . -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {{}} +; \
         tar x; nice -n 19 ~/.cargo/bin/cargo xtask deb"
    );
    let ssh = |script: &str| {
        let mut ssh = Command::new("ssh");
        ssh.args(["-o", "BatchMode=yes", LINUX, script]);
        ssh
    };
    run(ssh(&there).stdin(tar.stdout.ok_or("git archive gave nothing")?))?;
    run(&mut ssh(SIGN))?;
    let deb = format!("{NAME}-{VERSION}-Linux-amd64.deb");
    for file in [deb.clone(), format!("{deb}.asc")] {
        run(Command::new("scp").arg("-q").arg(format!("{LINUX}:{THERE}/signed/{file}")).arg(dist()?.join(&file)))?;
    }
    checksum(&dist()?.join(deb))
}

/// Signs the program and the package as debsigs does, and checks both, on the server.
const SIGN: &str = r#"set -euo pipefail
umask 077
program_key=2FF8B80FF66E5921E334EBF1FBBA271A411228C8 # Binary Code Signing 2026
package_key=2938A446D0963EB7EB27CAB6A1E1FFEDC7E79F5B # Debian Package Signing 2026
cd ~/podbooth-build
rm -rf signed work && mkdir signed work
name=$(basename source/dist/*.deb)
cd work
sign() { gpg --batch --yes --local-user "$1" --digest-algo SHA256 --detach-sign "${@:4}" --output "$3" "$2"; }
good() { gpg --batch --status-fd 1 --verify "$2" "$3" 2> /dev/null | grep -q "^\[GNUPG:\] VALIDSIG $1 " && echo "$3: signed by $1"; }
dpkg-deb -R ../source/dist/"$name" files
program=files/usr/bin/mcaster1podbooth
note=files/usr/share/doc/mcaster1podbooth/mcaster1podbooth.asc
sign $program_key $program $note --armor
good $program_key $note $program
chmod 644 $note
chmod 755 files
dpkg-deb --build --root-owner-group -Zxz files out.deb > /dev/null
ar x out.deb
cat debian-binary control.tar.xz data.tar.xz > whole
sign $package_key whole _gpgorigin
good $package_key _gpgorigin whole
# Added by hand: "ar q" would also rewrite the names that dpkg-deb gave the other parts.
size=$(stat -c %s _gpgorigin)
{ printf '%-16s%-12s%-6s%-6s%-8s%-10s`\n' _gpgorigin "$(date +%s)" 0 0 100644 "$size"; cat _gpgorigin; } >> out.deb
if ((size % 2)); then echo >> out.deb; fi
[[ "$(ar t out.deb | tr '\n' ' ')" == "debian-binary control.tar.xz data.tar.xz _gpgorigin " ]]
sign $package_key out.deb out.deb.asc --armor
good $package_key out.deb.asc out.deb
dpkg-deb --info out.deb > /dev/null
mv out.deb ../signed/"$name"
mv out.deb.asc ../signed/"$name".asc
chmod 644 ../signed/*
cd .. && rm -rf work"#;

/// The package itself, unsigned. Runs on Linux.
pub fn deb() -> Result<()> {
    run(Command::new("cargo").args(["build", "--release", "--locked", "-j", "4", "-p", "podbooth-app"]))?;
    let work = fresh("linux")?;
    let files = work.join("root");
    let put =
        |from: &str, to: String, mode: &str| run(Command::new("install").args(["-D", "-m", mode, from]).arg(files.join(to)));
    let program = format!("usr/bin/{PACKAGE}");
    put(&format!("target/release/{PACKAGE}"), program.clone(), "755")?;
    run(Command::new("strip").arg("--strip-unneeded").arg(files.join(&program)))?;
    put(&format!("packaging/linux/{PACKAGE}.desktop"), format!("usr/share/applications/{PACKAGE}.desktop"), "644")?;
    put("crates/app/assets/app.png", format!("usr/share/icons/hicolor/256x256/apps/{PACKAGE}.png"), "644")?;
    let doc = format!("usr/share/doc/{PACKAGE}");
    put("CHANGELOG.md", format!("{doc}/changelog"), "644")?;
    run(Command::new("gzip").arg("-9n").arg(files.join(&doc).join("changelog")))?;
    fs::write(
        files.join(&doc).join("copyright"),
        format!(
            "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\nUpstream-Name: {NAME}\nSource: \
             https://github.com/davestj/{NAME}\n\nFiles: *\nCopyright: 2026 David St. John\nLicense: GPL-3.0-or-later\n On Debian \
             systems the full text is in /usr/share/common-licenses/GPL-3.\n"
        ),
    )?;
    // What the program is linked with; the rest it opens by itself.
    fs::create_dir_all(work.join("debian"))?;
    fs::write(work.join("debian/control"), format!("Source: {PACKAGE}\n\nPackage: {PACKAGE}\nArchitecture: any\n"))?;
    let linked = Command::new("dpkg-shlibdeps").arg("-O").arg(files.join(&program)).current_dir(&work).output()?;
    let linked = String::from_utf8_lossy(&linked.stdout).trim().trim_start_matches("shlibs:Depends=").to_owned();
    if linked.is_empty() {
        return Err("dpkg-shlibdeps found nothing".into());
    }
    let size = output(Command::new("du").arg("-sk").arg(files.join("usr")))?;
    let size = size.split_whitespace().next().unwrap_or("0");
    // Debian's spelling: with "-alpha" it would take the finished version for an older one.
    let spelled = VERSION.replace('-', "~");
    let control = files.join("DEBIAN/control");
    fs::create_dir_all(files.join("DEBIAN"))?;
    fs::write(
        &control,
        format!(
            "Package: {PACKAGE}\nVersion: {spelled}\nArchitecture: amd64\nMaintainer: David St. John <keysmith@mcaster1.com>\n\
             Installed-Size: {size}\nDepends: {linked}, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-6, \
             libx11-xcb1, libxcursor1, libxi6, libvulkan1, fonts-dejavu-core\nRecommends: mesa-vulkan-drivers, \
             xdg-desktop-portal, pipewire-alsa | libasound2-plugins\nSection: sound\nPriority: optional\nHomepage: {SITE}\n\
             Description: podcast studio\n Record every microphone into its own file, cut and clean up the voices, add music\n \
             and chapters, make a stereo MP3, and publish it with its feed.\n .\n This is an early test version for Linux.\n"
        ),
    )?;
    println!("{}", fs::read_to_string(&control)?);
    put("packaging/linux/postinst", "DEBIAN/postinst".into(), "755")?;
    put("packaging/linux/postrm", "DEBIAN/postrm".into(), "755")?;
    run(Command::new("chmod").args(["-R", "u=rwX,go=rX"]).arg(&files))?;
    for old in fs::read_dir(dist()?)?.flatten().filter(|f| f.path().extension().is_some_and(|e| e == "deb")) {
        fs::remove_file(old.path())?;
    }
    let out = dist()?.join(format!("{NAME}-{VERSION}-Linux-amd64.deb"));
    run(Command::new("dpkg-deb").args(["--root-owner-group", "-Zxz", "--build"]).arg(&files).arg(out))
}
