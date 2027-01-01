// SPDX-License-Identifier: GPL-3.0-or-later
//! The running server, asked as a browser, a stranger and an nginx would. Only on this computer.
#![allow(clippy::unwrap_used)]

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;

use podbooth_web::{Info, PORTS, Running, Shared, check_name};
use rustls::pki_types::{CertificateDer, ServerName, pem::PemObject};

const PASSWORD: &str = "a long enough one";

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("podbooth-web-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn request(stream: &mut (impl Read + Write), method: &str, path: &str, host: &str, more: &str, body: &str) -> String {
    let length = body.len();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {length}\r\n\
         Content-Type: application/x-www-form-urlencoded\r\n{more}\r\n{body}"
    )
    .unwrap();
    let mut answer = Vec::new();
    // Without a proper goodbye, the end of an encrypted answer counts as an error.
    let _ = stream.read_to_end(&mut answer);
    String::from_utf8_lossy(&answer).into_owned()
}

fn ask(port: u16, method: &str, path: &str, host: &str, more: &str, body: &str) -> String {
    request(&mut TcpStream::connect(("127.0.0.1", port)).unwrap(), method, path, host, more, body)
}

fn code(answer: &str) -> u16 {
    answer.split(' ').nth(1).unwrap().parse().unwrap()
}

/// The server, its cookie header, and what its forms carry.
fn logged_in(port: u16) -> (String, String) {
    let answer = ask(port, "POST", "/admin/login", "localhost", "", &format!("password={}", PASSWORD.replace(' ', "+")));
    assert_eq!(code(&answer), 303, "{answer}");
    let set = answer.lines().find_map(|l| l.strip_prefix("set-cookie: ")).unwrap();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict"));
    let cookie = format!("Cookie: {}\r\n", set.split(';').next().unwrap());
    let page = ask(port, "GET", "/admin", "localhost", &cookie, "");
    let form = page.split("name=\"form\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
    (cookie, form)
}

#[test]
fn the_admin_area_is_closed_to_others() {
    let at = folder("admin");
    let shared = Shared::load(&at).unwrap();
    assert!(Running::start(&shared).is_err(), "it runs without a password");
    assert!(shared.set_password("short").is_err());
    shared.set_password(PASSWORD).unwrap();
    assert!(!std::fs::read_to_string(at.join("web.toml")).unwrap().contains(PASSWORD));
    shared.tell(Info { version: "1", show: "<script>x</script> & Co".into(), ..Info::default() });
    let server = Running::start(&shared).unwrap();
    let port = server.port;
    assert!(PORTS.contains(&port));
    let get = |path: &str, host: &str, more: &str| ask(port, "GET", path, host, more, "");

    let closed = get("/admin", "localhost", "");
    assert!(code(&closed) == 303 && closed.contains("location: /admin/login"), "{closed}");
    for path in ["/admin/public", "/admin/public/nginx.conf"] {
        assert_eq!(code(&get(path, "localhost", "")), 303, "{path}");
    }
    assert_eq!(code(&ask(port, "POST", "/admin/login", "localhost", "", "password=wrong")), 401);

    let (cookie, form) = logged_in(port);
    let page = get("/admin", &format!("localhost:{port}"), &cookie);
    assert!(page.contains("&lt;script&gt;x&lt;/script&gt; &amp; Co") && !page.contains("<script"), "{page}");
    assert!(page.contains("content-security-policy: default-src 'none'"));

    // Even with a stolen cookie: not through nginx, and not under another name.
    let proxied = format!("{cookie}X-Forwarded-For: 203.0.113.7\r\n");
    assert_eq!(code(&get("/admin", "localhost", &proxied)), 404);
    assert_eq!(code(&get("/admin", "evil.example.com", &cookie)), 421);
    assert_eq!(code(&get("/", "evil.example.com", "")), 421);

    // A form from another website doesn't know what ours carry.
    let save = |form: &str, name: &str| {
        let body = format!("form={form}&name={name}&nginx=here");
        ask(port, "POST", "/admin/public", "localhost", &cookie, &body)
    };
    assert_eq!(code(&save("guess", "studio.example.com")), 403);
    assert_eq!(shared.config().name, "");
    assert_eq!(code(&save(&form, "a.b%3B%7Dserver%7B")), 422);
    assert_eq!(code(&save(&form, "Studio.Example.com")), 303);
    assert_eq!(shared.config().name, "studio.example.com");
    let nginx = get("/admin/public/nginx.conf", "localhost", &cookie);
    assert!(nginx.contains("server_name studio.example.com;") && nginx.contains(&format!("proxy_pass http://127.0.0.1:{port};")));

    // Visitors through nginx see the front page, and nothing of the admin area.
    let front = get("/", "studio.example.com", "X-Forwarded-For: 203.0.113.7\r\n");
    assert!(code(&front) == 200 && front.contains("&lt;script&gt;"));
    assert_eq!(code(&get("/admin", "studio.example.com", &cookie)), 404);
    assert_eq!(code(&get("/check/anything", "studio.example.com", "")), 404);

    let out = ask(port, "POST", "/admin/logout", "localhost", &cookie, &format!("form={form}"));
    assert_eq!(code(&out), 303);
    assert_eq!(code(&get("/admin", "localhost", &cookie)), 303);

    for _ in 0..5 {
        assert_eq!(code(&ask(port, "POST", "/admin/login", "localhost", "", "password=wrong")), 401);
    }
    let right = format!("password={}", PASSWORD.replace(' ', "+"));
    assert_eq!(code(&ask(port, "POST", "/admin/login", "localhost", "", &right)), 429);
    drop(server);
    std::fs::remove_dir_all(at).unwrap();
}

#[test]
fn the_port_stays_and_speaks_both_ways() {
    let at = folder("port");
    let shared = Shared::load(&at).unwrap();
    shared.set_password(PASSWORD).unwrap();
    // Up there no other test looks for one while ours starts again.
    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    shared.change(|c| c.port = free).unwrap();
    let server = Running::start(&shared).unwrap();
    let port = server.port;
    assert_eq!(port, free);

    // Another one takes another port, and never one that somebody uses.
    let other = Shared::new(&folder("other"), shared.config());
    other.change(|c| c.port = 0).unwrap();
    assert_ne!(Running::start(&other).unwrap().port, port);
    let same = Shared::new(&folder("same"), shared.config());
    assert!(Running::start(&same).err().unwrap().to_string().contains("another program"));

    // Encrypted at the same port, with our own certificate.
    let file = at.join("web-certificate.pem");
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from_pem_file(&file).unwrap()).unwrap();
    #[allow(deprecated)]
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    let client = rustls::ClientConfig::builder_with_provider(ring).with_safe_default_protocol_versions().unwrap();
    let client = Arc::new(client.with_root_certificates(roots).with_no_client_auth());
    for name in ["localhost", "127.0.0.1"] {
        let tls = rustls::ClientConnection::new(client.clone(), ServerName::try_from(name).unwrap()).unwrap();
        let mut stream = rustls::StreamOwned::new(tls, TcpStream::connect(("127.0.0.1", port)).unwrap());
        assert_eq!(code(&request(&mut stream, "GET", "/admin/login", name, "", "")), 200, "{name}");
    }
    #[cfg(unix)]
    {
        let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(at.join("web-key.pem")).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o600);
    }

    // After a new start: the same port and the same certificate, so a browser doesn't ask again.
    let before = std::fs::read(&file).unwrap();
    drop(server);
    let again = Shared::load(&at).unwrap();
    assert_eq!(Running::start(&again).unwrap().port, port);
    assert_eq!(std::fs::read(&file).unwrap(), before);
    std::fs::remove_dir_all(at).unwrap();
}

#[test]
fn only_names_get_into_the_settings_of_nginx() {
    assert_eq!(check_name(" https://Studio.Example.com/ ").unwrap(), "studio.example.com");
    for bad in ["", "localhost", "10.0.0.1", "a b.com", "a.com; }", "-a.com", "a..com", "a.com/x", "ä.com", "a.com\nx"] {
        assert!(check_name(bad).is_err(), "{bad}");
    }
}

/// What the wizard writes, in a real nginx of our own. Left out where none is installed.
#[cfg(unix)]
#[test]
fn nginx_understands_the_settings() {
    use std::process::{Command, Stdio};
    if Command::new("nginx").arg("-v").stderr(Stdio::null()).status().is_err() {
        println!("no nginx here, nothing tested");
        return;
    }
    let at = folder("nginx");
    let shared = Shared::load(&at).unwrap();
    shared.set_password(PASSWORD).unwrap();
    let server = Running::start(&shared).unwrap();
    for elsewhere in [false, true] {
        shared.change(|c| (c.name, c.elsewhere) = ("studio.example.com".into(), elsewhere)).unwrap();
        let (cookie, _) = logged_in(server.port);
        let answer = ask(server.port, "GET", "/admin/public/nginx.conf", "localhost", &cookie, "");
        let site = answer.split("\r\n\r\n").nth(1).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        // Only this computer, and encrypted to ourselves instead of through the network.
        let mut site = site.replace("    listen [::]:80;\n", "").replace("listen 80;", &format!("listen 127.0.0.1:{port};"));
        if elsewhere {
            let from = site.find("https://").unwrap();
            let to = from + site[from..].find(';').unwrap();
            site.replace_range(from..to, &format!("https://127.0.0.1:{}", server.port));
        }
        let (dir, file) = (at.display(), at.join("nginx.conf"));
        let paths: String =
            ["client_body", "proxy", "fastcgi", "uwsgi", "scgi"].map(|p| format!("{p}_temp_path {dir}/{p};\n")).concat();
        std::fs::write(
            &file,
            format!(
                "daemon off;\npid {dir}/pid;\nerror_log {dir}/errors;\nevents {{}}\nhttp {{\naccess_log off;\n{paths}{site}}}\n"
            ),
        )
        .unwrap();
        let mut nginx = Command::new("nginx").arg("-c").arg(&file).arg("-p").arg(&at).stderr(Stdio::null()).spawn().unwrap();
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let front = ask(port, "GET", "/", "studio.example.com", "", "");
        let admin = ask(port, "GET", "/admin", "studio.example.com", &cookie, "");
        // Somebody outside claims to be this computer.
        let lie = ask(port, "GET", "/admin", "localhost", &cookie, "");
        let errors = std::fs::read_to_string(at.join("errors")).unwrap_or_default();
        let _ = Command::new("kill").arg(nginx.id().to_string()).status();
        nginx.wait().unwrap();
        assert_eq!((code(&front), code(&admin), code(&lie)), (200, 404, 404), "{errors}");
        assert!(front.contains("This studio runs on Mcaster1PodBooth"));
    }
    drop(server);
    std::fs::remove_dir_all(at).unwrap();
}
