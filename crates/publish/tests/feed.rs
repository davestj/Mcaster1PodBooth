// SPDX-License-Identifier: GPL-3.0-or-later
#![allow(clippy::unwrap_used)]
use podbooth_core::{Published, PublishedVideo, Show, ShowInfo};
use podbooth_publish::{Server, feed};

#[test]
fn the_feed_is_valid_and_has_only_published_episodes() {
    let library = std::env::temp_dir().join(format!("podbooth-feed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&library);
    let info = ShowInfo {
        title: "Rock & <Roll>".into(),
        author: "Dave \"D\"".into(),
        email: "a@example.com".into(),
        cover: "cover-1.jpg".into(),
        ..ShowInfo::default()
    };
    let show = Show::create(&library, info).unwrap();
    show.add_episode("Draft").unwrap();
    let mut episode = show.add_episode("Pilot \u{1} & friends").unwrap();
    let date = "2026-12-29T18:00:00-08:00[America/Los_Angeles]".parse().unwrap();
    episode.info.published = Some(Published {
        date,
        file: "002-pilot.mp3".into(),
        bytes: 1234,
        seconds: 60,
        video: Some(PublishedVideo { file: "002-pilot.mp4".into(), bytes: 98765 }),
    });
    episode.save().unwrap();
    let server = Server { public_url: "https://example.com/show/".into(), ..Server::default() };
    let xml = feed(&show.info, &show.episodes().0, &server);
    assert!(!xml.contains("Draft"));
    assert!(xml.contains("<title>Rock &amp; &lt;Roll&gt;</title>"));
    assert!(xml.contains("url=\"https://example.com/show/002-pilot.mp3\" length=\"1234\""), "{xml}");
    assert!(xml.contains("<itunes:image href=\"https://example.com/show/cover-1.jpg\"/>"), "{xml}");
    assert!(xml.contains("<pubDate>Tue, 29 Dec 2026 18:00:00 -0800</pubDate>"), "{xml}");
    assert!(xml.contains("<podcast:alternateEnclosure type=\"video/mp4\" length=\"98765\" height=\"720\">"), "{xml}");
    assert!(xml.contains("<podcast:source uri=\"https://example.com/show/002-pilot.mp4\"/>"), "{xml}");
    let file = library.join("feed.xml");
    std::fs::write(&file, &xml).unwrap();
    let check = std::process::Command::new("xmllint").arg("--noout").arg(&file).output();
    if let Ok(done) = check {
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    }
    std::fs::remove_dir_all(library).unwrap();
}
