use ferrite_core::{parse_xmltv_streaming, CatalogStore};
use flate2::{write::GzEncoder, Compression};
use std::io::Write;

#[test]
fn raw_and_compressed_guides_decode_references_once_and_keep_cdata_literal() {
    let xml = [
        br#"<tv>
        <channel ID="news&amp;tv"><display-name>News &#38; TV</display-name></channel>
        <programme channel="news&amp;tv" start="20260101000000 +0000">
            <title>A &amp; B &#x2605; <![CDATA[&amp;]]> &lt;Live&gt;</title>
            <desc>R &amp; D &unknown; &#0; &amp;lt;</desc>
            <category>"#
            .as_slice(),
        b"Caf\xe9 & TV",
        b"</category></programme></tv>",
    ]
    .concat();
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(&xml).unwrap();
    let gzip = encoder.finish().unwrap();
    for input in [xml.as_slice(), gzip.as_slice()] {
        let mut channels = Vec::new();
        let mut shows = Vec::new();
        parse_xmltv_streaming(
            input,
            |channel| {
                channels.push(channel);
                Ok(())
            },
            |show| {
                shows.push(show);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].id, "news&tv");
        assert_eq!(channels[0].display_names, ["News & TV"]);
        assert_eq!(shows.len(), 1);
        assert_eq!(shows[0].channel_id, channels[0].id);
        assert_eq!(shows[0].title, "A & B ★ &amp; <Live>");
        assert_eq!(
            shows[0].description.as_deref(),
            Some("R & D &unknown; &#0; &lt;")
        );
        assert_eq!(shows[0].category.as_deref(), Some("Caf� & TV"));
    }
}

#[test]
fn mismatched_tags_do_not_emit_an_incomplete_programme() {
    let xml =
        br#"<tv><programme channel="x" start="20260101000000 +0000"><title>News</title></tv>"#;
    let result = parse_xmltv_streaming(xml, |_| Ok(()), |_| panic!("unexpected programme"));
    assert!(result.unwrap_err().contains("XMLTV parse error"));
}

#[test]
fn invalid_utf8_does_not_hide_mismatched_xmltv_tags() {
    let xml = b"<tv><x\xff></x\xfe></tv>";
    assert!(parse_xmltv_streaming(xml, |_| Ok(()), |_| Ok(())).is_err());
}

#[test]
fn literal_replacement_in_a_name_is_independent_of_other_repairs() {
    let parts = [
        "<tv><x�></x�>".as_bytes(),
        b"<channel id=\"a\"><display-name><![CDATA[Caf\xe9]]></display-name></channel></tv>",
    ];
    let mut gzip = Vec::new();
    for part in parts {
        let mut encoder = GzEncoder::new(&mut gzip, Compression::fast());
        encoder.write_all(part).unwrap();
        encoder.finish().unwrap();
    }
    for input in [parts.concat(), gzip] {
        let mut names = Vec::new();
        parse_xmltv_streaming(
            &input,
            |channel| {
                names.extend(channel.display_names);
                Ok(())
            },
            |_| panic!("unexpected programme"),
        )
        .unwrap();
        assert_eq!(names, ["Caf�"]);
    }
}

#[test]
fn malformed_xmltv_rolls_back_replaced_programmes_and_search_entries() {
    let mut store = CatalogStore::open_in_memory().unwrap();
    let playlist = "#EXTM3U\n#EXTINF:-1 tvg-id=\"x\",News\nhttps://example.com/news.ts\n";
    store
        .import_playlist_text(None, "News", None, playlist)
        .unwrap();
    let guide = |title: &str, end: &str| {
        format!(
            r#"<tv><channel id="x"><display-name>News</display-name></channel>
        <programme channel="x" start="20260101000000 +0000" stop="20260101010000 +0000">
            <title>{title}</title>
        </programme>{end}"#
        )
    };
    let first = guide("Original", "</tv>");
    store.import_epg_bytes(first.as_bytes(), 0).unwrap();
    let bad = guide("Replacement", "<channel></tv>");
    assert!(store.import_epg_bytes(bad.as_bytes(), 0).is_err());
    let mut ambiguous = guide("Replacement", "").into_bytes();
    ambiguous.extend_from_slice(b"<x\xff></x\xfe></tv>");
    assert!(store.import_epg_bytes(&ambiguous, 0).is_err());
    let hits = store.search_programmes("Original", 0, 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].title, "Original");
    assert!(store
        .search_programmes("Replacement", 0, 10)
        .unwrap()
        .is_empty());
}

#[test]
fn xmltv_keeps_split_utf8_and_replaces_bad_bytes_across_gzip_members() {
    let mut xml = b"<tv><channel id=\"a\xff\"><display-name>".to_vec();
    xml.resize(64 * 1024 - 1, b' ');
    xml.extend_from_slice("📺 台灣".as_bytes());
    xml.extend_from_slice(b"\xe2\x82</display-name></channel></tv>");
    let mut gzip = Vec::new();
    for member in xml.chunks(64 * 1024) {
        let mut encoder = GzEncoder::new(&mut gzip, Compression::fast());
        encoder.write_all(member).unwrap();
        encoder.finish().unwrap();
    }
    for input in [&xml, &gzip] {
        let mut names = Vec::new();
        parse_xmltv_streaming(
            input,
            |channel| {
                assert_eq!(channel.id, "a�");
                names.extend(channel.display_names);
                Ok(())
            },
            |_| panic!("unexpected programme"),
        )
        .unwrap();
        assert_eq!(names, ["📺 台灣�"]);
    }
}
