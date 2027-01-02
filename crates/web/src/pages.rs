// SPDX-License-Identifier: GPL-3.0-or-later
//! The pages. Without scripts, so that none can be smuggled in.

use crate::proxy::{self, Finding};
use crate::{Config, Info, own_address};

pub const STYLE: &str = include_str!("../assets/style.css");
pub const ICON: &[u8] = include_bytes!("../assets/icon.png");

fn safe(text: &str) -> String {
    text.chars().fold(String::with_capacity(text.len()), |mut out, c| {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
        out
    })
}

fn page(title: &str, menu: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" \
         content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\"><title>{} · Mcaster1PodBooth</title>\
         <link rel=\"icon\" href=\"/icon.png\"><link rel=\"stylesheet\" href=\"/style.css\"></head><body><header>\
         <img src=\"/icon.png\" alt=\"\" width=\"32\" height=\"32\"><strong>Mcaster1PodBooth</strong>{menu}</header><main>\
         <h1>{}</h1>{body}</main></body></html>",
        safe(title),
        safe(title)
    )
}

fn admin(title: &str, form: &str, body: &str) -> String {
    let menu = format!(
        "<nav><a href=\"/admin\">Overview</a><a href=\"/admin/public\">Going public</a>\
         <form method=\"post\" action=\"/admin/logout\"><input type=\"hidden\" name=\"form\" value=\"{form}\">\
         <button class=\"quiet\">Log out</button></form></nav>"
    );
    page(title, &menu, body)
}

pub fn message(title: &str, text: &str) -> String {
    page(title, "", &format!("<section><p>{}</p></section>", safe(text)))
}

/// What everyone may see.
pub fn front(info: &Info) -> String {
    let show = if info.show.is_empty() { "A podcast studio" } else { &info.show };
    message(show, "This studio runs on Mcaster1PodBooth.")
}

pub fn login(problem: Option<&str>) -> String {
    let problem = problem.map(|p| format!("<p class=\"bad\" role=\"alert\">{}</p>", safe(p))).unwrap_or_default();
    let body = format!(
        "<section class=\"narrow\">{problem}<form method=\"post\" action=\"/admin/login\"><label for=\"password\">Password</label>\
         <input id=\"password\" name=\"password\" type=\"password\" autocomplete=\"current-password\" required autofocus>\
         <button>Log in</button></form><p class=\"dim\">You chose it in PodBooth, under Preferences, Web server. \
         There you can also set a new one.</p></section>"
    );
    page("Log in", "", &body)
}

pub fn overview(form: &str, config: &Config, info: &Info) -> String {
    let or = |text: &str| if text.is_empty() { "None open".to_owned() } else { safe(text) };
    let state = if info.recording { "<span class=\"air\">Recording</span>" } else { "Ready" };
    let network = match own_address().filter(|_| config.network) {
        Some(here) => format!("https://{here}:{}", config.port),
        None => "Off. Switch it on in PodBooth, under Preferences, Web server".to_owned(),
    };
    let public = match (config.name.as_str(), config.tested.as_str()) {
        ("", _) => "Not set up. <a href=\"/admin/public\">Go public</a>".to_owned(),
        (name, "") => format!("{}, not tested yet. <a href=\"/admin/public\">Go on</a>", safe(name)),
        (name, day) => format!("<a href=\"https://{0}/\">https://{0}</a>, tested on {1}", safe(name), safe(day)),
    };
    let rows = [
        ("Show", or(&info.show)),
        ("Episode", or(&info.episode)),
        ("Studio", state.to_owned()),
        ("This computer", format!("http://localhost:{}", config.port)),
        ("Local network", network),
        ("Internet", public),
        ("Version", safe(info.version)),
    ];
    let rows: String = rows.iter().map(|(name, value)| format!("<dt>{name}</dt><dd>{value}</dd>")).collect();
    admin("Overview", form, &format!("<section><dl>{rows}</dl></section>"))
}

pub fn public(form: &str, config: &Config, findings: &[Finding], problem: Option<&str>) -> String {
    let problem = problem.map(|p| format!("<p class=\"bad\" role=\"alert\">{}</p>", safe(p))).unwrap_or_default();
    let checked = |on: bool| if on { " checked" } else { "" };
    let mut body = format!(
        "<p>People on the internet reach your studio through nginx, a web server that runs in front of PodBooth. Let's Encrypt \
         gives it a free certificate. PodBooth changes nothing on a server or router by itself: you do each step, and it checks \
         them at the end.</p>\
         <section><h2><b>1</b> Name</h2>{problem}<form method=\"post\" action=\"/admin/public\">\
         <input type=\"hidden\" name=\"form\" value=\"{form}\"><label for=\"name\">Name of your studio on the internet</label>\
         <input id=\"name\" name=\"name\" value=\"{}\" placeholder=\"studio.example.com\" autocapitalize=\"none\" spellcheck=\"false\" \
         required><fieldset><legend>Where does nginx run?</legend>\
         <label><input type=\"radio\" name=\"nginx\" value=\"here\"{}> On this computer</label>\
         <label><input type=\"radio\" name=\"nginx\" value=\"elsewhere\"{}> On another computer in the same network</label></fieldset>\
         <button>Save</button></form><p class=\"dim\">In the DNS of your domain, the name has to point to the public address of \
         your network.</p></section>",
        safe(&config.name),
        checked(!config.elsewhere),
        checked(config.elsewhere),
    );
    if config.name.is_empty() {
        return admin("Going public", form, &body);
    }
    if config.elsewhere && !config.network {
        body.push_str(
            "<p class=\"bad\" role=\"alert\">nginx can't reach PodBooth yet. In PodBooth, under Preferences, Web server, switch on \
             \"Others in my network may connect\".</p>",
        );
    }
    let name = safe(&config.name);
    body.push_str(&format!(
        "<section><h2><b>2</b> Settings for nginx</h2><p><a class=\"button\" href=\"/admin/public/nginx.conf\" \
         download>Download {name}.conf</a></p><details><summary>Show it</summary><pre>{}</pre></details></section>\
         <section><h2><b>3</b> Switch it on</h2><p>On the computer with nginx, in the folder with that file. This is for Debian and \
         Ubuntu.</p><pre>{}</pre><p class=\"dim\">certbot asks for your email address, and renews the certificate by itself. \
         Your router has to pass ports 80 and 443 on to that computer.</p></section>",
        safe(&proxy::nginx(config)),
        safe(&proxy::commands(config)),
    ));
    let found: String = findings
        .iter()
        .map(|f| match &f.result {
            Ok(text) => format!("<li class=\"good\"><b>{}</b> {}</li>", f.what, safe(text)),
            Err(text) => format!("<li class=\"wrong\"><b>{}</b> {}</li>", f.what, safe(text)),
        })
        .collect();
    let found = if found.is_empty() { found } else { format!("<ul class=\"found\" role=\"status\">{found}</ul>") };
    let done = match config.tested.as_str() {
        "" => String::new(),
        day => format!("<p class=\"good\">Your studio was reachable at https://{name} on {}.</p>", safe(day)),
    };
    body.push_str(&format!(
        "<section><h2><b>4</b> Test</h2><p>PodBooth calls its own public address and tells what is missing.</p>{done}{found}\
         <form method=\"post\" action=\"/admin/public/test\"><input type=\"hidden\" name=\"form\" value=\"{form}\">\
         <button>Test now</button></form><p class=\"dim\">Some routers don't let you reach your own public address from inside. \
         If the test fails though everything is right, open https://{name} on a phone without Wi-Fi.</p></section>"
    ));
    admin("Going public", form, &body)
}
