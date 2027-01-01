// SPDX-License-Identifier: GPL-3.0-or-later
//! The teleprompter in the browser of a phone, a tablet or a TV. The page never ends: whatever changes is added to it as
//! another style, and the device itself rolls the script from one place to the next. So it needs no program of its own.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{sleep, spawn};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};

use crate::prompter::{Board, EDGE, LEADING, Line, OTHER, READING, Shared, Tally, lock};

/// More than anyone puts up, and few enough to do no harm.
const MOST: usize = 12;
const TICK: Duration = Duration::from_millis(40);

pub struct Server {
    pub address: String,
    stop: Arc<AtomicBool>,
    viewers: Arc<AtomicUsize>,
}

impl Server {
    /// Only while the teleprompter is on, at a port that is free, below a name that can't be guessed.
    pub fn start(board: Shared) -> Result<Self> {
        let here = own_address().context("this computer is in no network")?;
        Self::open(board, Ipv4Addr::UNSPECIFIED, here)
    }

    fn open(board: Shared, on: Ipv4Addr, here: IpAddr) -> Result<Self> {
        let listener = TcpListener::bind((on, 0)).context("opening the page for other devices")?;
        listener.set_nonblocking(true)?;
        let name = name()?;
        let address = format!("http://{here}:{}/{name}", listener.local_addr()?.port());
        let (stop, viewers) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let server = Self { address, stop: stop.clone(), viewers: viewers.clone() };
        let open = Arc::new(AtomicUsize::new(0));
        spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) if open.load(Ordering::Relaxed) < MOST => {
                        open.fetch_add(1, Ordering::Relaxed);
                        let (board, stop, viewers, open) = (board.clone(), stop.clone(), viewers.clone(), open.clone());
                        let name = name.clone();
                        spawn(move || {
                            // The device went away, or was none of ours.
                            let _ = serve(stream, &name, &board, &stop, &viewers);
                            open.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == ErrorKind::WouldBlock => sleep(TICK),
                    Err(_) => sleep(Duration::from_millis(500)),
                }
            }
        });
        Ok(server)
    }

    pub fn viewers(&self) -> usize {
        self.viewers.load(Ordering::Relaxed)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The address that others in the network reach us at. Nothing is sent to find out.
fn own_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    Some(socket.local_addr().ok()?.ip()).filter(|ip| !ip.is_unspecified())
}

/// Short, as someone may have to type it on a TV. Without letters that look alike.
fn name() -> Result<String> {
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|e| anyhow!("no random numbers: {e}"))?;
    Ok(random.iter().map(|r| char::from(LETTERS[usize::from(r % 32)])).collect())
}

/// What a browser asked for, if it is a plain question for a page.
fn asked(stream: &mut TcpStream) -> Option<String> {
    let begun = Instant::now();
    let mut head = Vec::new();
    let mut part = [0; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut part).ok()?;
        head.extend_from_slice(&part[..n]);
        if n == 0 || head.len() > 8192 || begun.elapsed().as_secs() > 5 {
            return None;
        }
    }
    let line = String::from_utf8_lossy(&head);
    let mut words = line.lines().next()?.split(' ');
    (words.next() == Some("GET")).then(|| words.next().unwrap_or_default().to_owned())
}

fn serve(mut stream: TcpStream, name: &str, board: &Shared, stop: &AtomicBool, viewers: &AtomicUsize) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.set_nodelay(true)?;
    if asked(&mut stream).is_none_or(|path| path.strip_prefix('/') != Some(name)) {
        // Slowly, for whoever is trying names.
        sleep(Duration::from_millis(300));
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    }
    stream.write_all(HEAD.as_bytes())?;
    viewers.fetch_add(1, Ordering::Relaxed);
    let result = follow(&mut stream, board, stop);
    viewers.fetch_sub(1, Ordering::Relaxed);
    result
}

const HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\n\
Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nX-Content-Type-Options: nosniff\r\n\
Referrer-Policy: no-referrer\r\nConnection: close\r\n\r\n<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Teleprompter</title><style>\
html,body{margin:0;height:100%;background:#000;color:#fff;overflow:hidden;font-family:system-ui,-apple-system,Roboto,Arial,sans-serif;\
font-weight:700}#all{position:fixed;top:0;left:0;right:0;bottom:0;overflow:hidden}.s{position:absolute;left:0;top:0;white-space:pre;\
will-change:transform}#here{position:absolute;left:1vw;border:solid transparent;border-width:1.6vw 0 1.6vw 2.2vw;\
border-left-color:#ffc42e;margin-top:-1.6vw}#air{position:absolute;right:1.6vw;top:1.6vw;width:1.8vw;height:1.8vw;border-radius:50%;\
background:#ef4444;display:none}.t{position:fixed;top:0;left:0;right:0;bottom:0;border:.8vw solid #ffc42e;background:#000;\
display:none;text-align:center;padding-top:25vh;line-height:1.3}.c{position:absolute;top:0;left:0;right:0;\
background:#ffc42e;color:#0d2342;text-align:center;line-height:1.5;display:none;overflow:hidden}b{display:block;color:#ffc42e;margin-top:3vh}\
u{text-decoration:none;color:#ffc42e}#seg,#on{position:absolute;font-size:2.4vw;padding:.3vw 1vw;border-radius:.6vw;display:none}\
#seg{left:1vw;bottom:1vw;background:#000}#on{right:5vw;top:1.1vw}</style></head><body><div id=\"all\"><div id=\"here\"></div>\
<div id=\"air\"></div><div id=\"seg\"></div><div id=\"on\"></div>";

fn follow(stream: &mut TcpStream, board: &Shared, stop: &AtomicBool) -> std::io::Result<()> {
    let (mut version, mut pages) = (None, 0_u32);
    let mut lines: Option<(Arc<Vec<Line>>, f32)> = None;
    let (mut wrote, mut told) = (Instant::now(), None);
    while !stop.load(Ordering::Relaxed) {
        let now = lock(board).clone();
        let text = now.light.as_ref().map(|l| brief(l.left()));
        if version == Some(now.version) && text != told {
            stream.write_all(light(&now).as_bytes())?;
            (told, wrote) = (text, Instant::now());
            continue;
        }
        if version == Some(now.version) {
            // Also how we notice that the device is gone.
            if wrote.elapsed() > Duration::from_secs(2) {
                stream.write_all(b"<!-- -->\n")?;
                wrote = Instant::now();
            }
            sleep(TICK);
            continue;
        }
        version = Some(now.version);
        if lines.as_ref().is_none_or(|(l, size)| !Arc::ptr_eq(l, &now.lines) || *size != now.size) {
            pages += 1;
            stream.write_all(script(&now, pages).as_bytes())?;
            lines = Some((now.lines.clone(), now.size));
        }
        stream.write_all(look(&now, pages).as_bytes())?;
        stream.write_all(light(&now).as_bytes())?;
        told = text;
        if now.scroll.running() {
            // First to where it is, which it has to have drawn, then on from there until the end.
            sleep(Duration::from_millis(150));
            let latest = lock(board).clone();
            if latest.version == now.version && latest.scroll.running() {
                let to = latest.lines.len().saturating_sub(1) as f64;
                stream.write_all(place(&latest, pages, to, latest.scroll.left()).as_bytes())?;
            }
        }
        wrote = Instant::now();
    }
    stream.write_all(b"<style>#all{display:none}</style></body></html>")
}

fn script(board: &Board, page: u32) -> String {
    let mut out = String::new();
    if page > 1 {
        let _ = write!(out, "<style>#s{}{{display:none}}</style>", page - 1);
    }
    let (size, tall) = (board.size, board.size * LEADING);
    let _ = write!(
        out,
        "<style>i{{font-style:normal;color:rgb({OTHER},{OTHER},{OTHER})}}#s{page}{{font-size:{size:.2}vw;line-height:{tall:.3}vw;padding-left:{:.1}vw;margin-top:calc({:.1}vh - {:.3}vw)}}\
         #here{{top:{:.1}vh}}.t{{font-size:{size:.2}vw}}</style><div class=\"s\" id=\"s{page}\">",
        EDGE * 100.0,
        READING * 100.0,
        tall / 2.0,
        READING * 100.0,
    );
    for line in board.lines.iter() {
        let (open, close) = match line {
            Line { news: true, .. } => ("<u>", "</u>\n"),
            Line { other: true, .. } => ("<i>", "</i>\n"),
            _ => ("", "\n"),
        };
        out.push_str(open);
        escape(&line.words, &mut out);
        out.push_str(close);
    }
    out + "</div>"
}

/// What is left of a segment. In minutes as long as that is enough, as every change makes the page a little longer.
fn brief(left: f64) -> String {
    match left {
        l if l > 60.0 => format!("{:.0} min", (l / 60.0).ceil()),
        l if l > 0.0 => format!("{:.0} s", l.ceil()),
        l if l > -60.0 => format!("{:.0} s over", (-l / 5.0).floor() * 5.0),
        l => format!("{:.0} min over", (-l / 60.0).floor()),
    }
}

fn light(board: &Board) -> String {
    let Some(light) = &board.light else { return "<style>#seg,#on{display:none}</style>\n".to_owned() };
    // In a style, where everything but letters and digits is written as its number.
    let quote = |text: &str| {
        text.chars().fold(String::new(), |mut out, c| {
            if c.is_ascii_alphanumeric() {
                out.push(c)
            } else {
                let _ = write!(out, "\\{:x} ", u32::from(c));
            }
            out
        })
    };
    let left = light.left();
    let color = if left <= 0.0 {
        "#fca5a5"
    } else if left <= crate::rundown::SOON {
        "#ffc42e"
    } else {
        "#bebebe"
    };
    let name: String = light.segment.chars().take(40).collect();
    let mut out = format!(
        "<style>#seg{{display:block;color:{color}}}#seg::after{{content:\"{}\"}}",
        quote(&format!("{name}  {}", brief(left)))
    );
    let _ = match light.tally {
        Tally::Off => write!(out, "#on{{display:none}}"),
        tally => write!(
            out,
            "#on{{display:block;background:{}}}#on::after{{content:\"{}\"}}",
            if tally == Tally::On { "#b91c1c" } else { "#15803d" },
            quote(tally.word().map_or("", |w| w.0))
        ),
    };
    out + "</style>\n"
}

/// Text stays text, whatever is in it.
fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

fn place(board: &Board, page: u32, line: f64, seconds: f64) -> String {
    let y = line * f64::from(board.size * LEADING);
    format!("<style>#s{page}{{transition:transform {seconds:.3}s linear;transform:translateY(-{y:.3}vw)}}</style>\n")
}

fn look(board: &Board, page: u32) -> String {
    let shown = |on: bool| if on { "block" } else { "none" };
    let turned = if board.mirror { "scaleX(-1)" } else { "none" };
    let air = shown(board.on_air);
    let mut rest = format!("<style>#all{{transform:{turned}}}#air{{display:{air}}}.t,.c{{display:none}}</style>");
    if let Some(cue) = &board.cue {
        let (id, size) = (board.version, 8.0_f32.min(150.0 / cue.chars().count().max(1) as f32));
        // Inside of what is mirrored.
        let _ = write!(
            rest,
            "<style>#c{id}{{display:block;font-size:{size:.2}vw;transform:{turned}}}</style><div class=\"c\" id=\"c{id}\">"
        );
        escape(cue, &mut rest);
        rest.push_str("</div>");
    }
    if let Some(name) = &board.test {
        // The newest one is the one that shows.
        let id = board.version;
        let _ = write!(
            rest,
            "<style>#t{id}{{display:block}}</style><div class=\"t\" id=\"t{id}\">Your script will be here<br>in letters of this size<b>"
        );
        escape(name, &mut rest);
        rest.push_str("</b></div>");
    }
    rest + &place(board, page, board.scroll.now(), 0.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_until(stream: &mut TcpStream, text: &mut String, what: &str) {
        let begun = Instant::now();
        while !text.contains(what) {
            assert!(begun.elapsed().as_secs() < 20, "{what} is not in {text}");
            let mut part = [0; 4096];
            let n = stream.read(&mut part).unwrap();
            assert!(n > 0, "ended without {what}: {text}");
            text.push_str(&String::from_utf8_lossy(&part[..n]));
        }
    }

    #[test]
    fn a_browser_follows_the_script() {
        let board = Shared::default();
        {
            let mut b = lock(&board);
            b.size = 5.0;
            let line = |words: &str, other| Line { words: words.into(), other, ..Line::default() };
            b.load(vec![line("Hello <b>you</b> & me", false), line("Second", true), line("Third", false)], 1.0);
        }
        // Only on this computer: a firewall would hold back a program it doesn't know yet, and ask.
        let server = Server::open(board.clone(), Ipv4Addr::LOCALHOST, Ipv4Addr::LOCALHOST.into()).unwrap();
        let address = server.address.clone();
        let (host, name) = address.strip_prefix("http://").unwrap().split_once('/').unwrap();
        let ask = |path: &str| {
            let mut stream = TcpStream::connect(host).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            write!(stream, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            stream
        };
        let mut wrong = String::new();
        ask("/").read_to_string(&mut wrong).unwrap();
        assert!(wrong.starts_with("HTTP/1.1 404") && !wrong.contains("Hello"));
        let (mut stream, mut text) = (ask(&format!("/{name}")), String::new());
        read_until(&mut stream, &mut text, "Hello &lt;b&gt;you&lt;/b&gt; &amp; me\n<i>Second</i>\nThird\n</div>");
        read_until(&mut stream, &mut text, "translateY(-0.000vw)");
        assert_eq!(server.viewers(), 1);
        {
            let mut b = lock(&board);
            b.cue = Some("Wrap <up>".into());
            b.version += 1;
        }
        read_until(&mut stream, &mut text, ">Wrap &lt;up&gt;</div>");
        {
            let mut b = lock(&board);
            let until = Instant::now() + Duration::from_secs(150);
            b.light = Some(crate::prompter::Light { tally: Tally::Next, segment: "A\"}</style>".into(), until });
            b.version += 1;
        }
        // Nothing of the title can end the style.
        read_until(&mut stream, &mut text, "#seg::after{content:\"A\\22 \\7d \\3c \\2f style\\3e \\20 \\20 3\\20 min\"}");
        read_until(&mut stream, &mut text, "YOU\\20 ARE\\20 NEXT");
        lock(&board).move_to(0.0, true);
        // Two lines at one a second, each 6.5 vw high.
        text.clear();
        read_until(&mut stream, &mut text, "translateY(-13.000vw)");
        let left: f64 = text.rsplit("transform ").next().unwrap().split('s').next().unwrap().parse().unwrap();
        assert!((1.5..1.9).contains(&left), "{left}");
        drop(server);
        read_until(&mut stream, &mut text, "</html>");
        sleep(TICK * 3);
        assert!(TcpStream::connect_timeout(&host.parse().unwrap(), Duration::from_millis(500)).is_err());
    }
}
