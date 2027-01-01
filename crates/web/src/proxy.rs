// SPDX-License-Identifier: GPL-3.0-or-later
//! Going public: what nginx needs, and whether it works.

use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use podbooth_publish::get_with;
use serde::{Deserialize, Serialize};

use crate::{Config, own_address};

/// A name for the internet. It ends up in the settings of nginx, so nothing else gets through.
pub fn name(text: &str) -> Result<String> {
    let text = text.trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
    let part = |p: &str| {
        let fine = p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        (1..=63).contains(&p.len()) && fine && !p.starts_with('-') && !p.ends_with('-')
    };
    let number = text.parse::<IpAddr>().is_ok();
    let good = !number && text.len() <= 253 && text.split('.').count() >= 2 && text.split('.').all(part);
    ensure!(good, "enter a name such as studio.example.com");
    Ok(text)
}

/// Where nginx finds us.
fn target(config: &Config) -> String {
    match own_address().filter(|_| config.elsewhere) {
        // Through the network only encrypted.
        Some(here) => format!("https://{here}:{}", config.port),
        None => format!("http://127.0.0.1:{}", config.port),
    }
}

pub fn nginx(config: &Config) -> String {
    let (name, target) = (&config.name, target(config));
    let own = if config.elsewhere {
        "\n        # PodBooth signs its own certificate, and both are in the same network.\n        proxy_ssl_verify off;"
    } else {
        ""
    };
    format!(
        r#"# Mcaster1PodBooth, {name}
# certbot adds the certificate and port 443 to this file.
map $http_upgrade $podbooth_connection {{
    default upgrade;
    ''      close;
}}

server {{
    listen 80;
    listen [::]:80;
    server_name {name};

    client_max_body_size 4g;

    location / {{
        proxy_pass {target};{own}
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $remote_addr;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $podbooth_connection;
        proxy_buffering off;
        proxy_request_buffering off;
        proxy_read_timeout 1h;
        proxy_send_timeout 1h;
    }}
}}
"#
    )
}

/// For Debian and Ubuntu, where most of them run.
pub fn commands(config: &Config) -> String {
    let name = &config.name;
    format!(
        "sudo apt install nginx certbot python3-certbot-nginx\n\
         sudo cp {name}.conf /etc/nginx/sites-available/{name}.conf\n\
         sudo ln -s /etc/nginx/sites-available/{name}.conf /etc/nginx/sites-enabled/\n\
         sudo nginx -t && sudo systemctl reload nginx\n\
         sudo certbot --nginx --redirect -d {name}"
    )
}

/// What our own public address answers when we ask it.
#[derive(Serialize, Deserialize)]
pub struct Echo {
    pub code: String,
    pub encrypted: bool,
    pub forwarded: bool,
    pub upgrade: bool,
}

#[derive(Debug, Clone)]
pub struct Finding {
    pub what: &'static str,
    pub result: Result<String, String>,
}

/// From the name to the page, and stops at the first thing that is missing. Takes a while.
pub fn test(name: &str, code: &str) -> Vec<Finding> {
    let mut all = Vec::new();
    let mut add = |what, result: Result<String>| {
        let good = result.is_ok();
        all.push(Finding { what, result: result.map_err(|e| format!("{e:#}")) });
        good
    };
    let places: Vec<_> = (name, 443).to_socket_addrs().map(Iterator::collect).unwrap_or_default();
    let Some(place) = places.first().copied() else {
        add("Name", Err(anyhow::anyhow!("{name} leads nowhere yet. Add it to the DNS of your domain; that can take an hour")));
        return all;
    };
    add("Name", Ok(format!("leads to {}", place.ip())));
    for (what, port) in [("Port 80", 80), ("Port 443", 443)] {
        let mut at = place;
        at.set_port(port);
        let open = TcpStream::connect_timeout(&at, Duration::from_secs(5)).map(|_| "answers".to_owned());
        let why = "doesn't answer. Is nginx running, and does your router pass this port on to it?";
        if !add(what, open.context(why)) {
            return all;
        }
    }
    let answer = get_with(&format!("https://{name}/check/{code}"), &[("Upgrade", "websocket")]);
    let (status, body) = match answer {
        Ok(answer) => answer,
        Err(e) => {
            add("Certificate", Err(e.context("no encrypted connection. Did certbot finish?")));
            return all;
        }
    };
    add("Certificate", Ok("valid".into()));
    let echo = serde_json::from_str::<Echo>(&body).ok().filter(|e| status == 200 && e.code == code);
    let Some(echo) = echo else {
        let why = match status {
            502..=504 => "nginx answers, but doesn't reach PodBooth. Are the address and port in its settings right?",
            _ => "another website answers under this name, not PodBooth",
        };
        add("PodBooth", Err(anyhow::anyhow!("{why} (code {status})")));
        return all;
    };
    add("PodBooth", Ok("answers".into()));
    let sure = |good: bool, yes: &str, no: &'static str| if good { Ok(yes.to_owned()) } else { Err(anyhow::anyhow!(no)) };
    add(
        "Visitors",
        sure(
            echo.forwarded && echo.encrypted,
            "recognized",
            "nginx doesn't pass on who visits: the lines X-Forwarded are missing",
        ),
    );
    add(
        "Live connection",
        sure(echo.upgrade, "works", "nginx doesn't pass on WebSocket: the lines Upgrade and Connection are missing"),
    );
    all
}
