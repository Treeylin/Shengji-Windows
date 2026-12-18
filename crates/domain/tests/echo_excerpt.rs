use shengji_domain::{EchoExcerpt, ReviewRef, Segment, Track};

fn seg(raw: &str) -> Segment {
    Segment {
        id: "seg-1".into(),
        ordinal: 1,
        track: Track::Meeting,
        start_ms: 0,
        end_ms: 1000,
        raw: raw.into(),
        display: raw.into(),
        speaker_id: None,
        manual_text: None,
        speaker_override: false,
        hidden_echo: false,
        possible_echo: false,
        restored: false,
        needs_review: false,
        reviews: None,
        echo_excerpt: Some(EchoExcerpt {
            original: 0,
            start: 0,
            end: 0,
            source_time_ms: 0,
        }),
        paired_index: None,
        shared_edge: None,
        echo_reviewed: None,
    }
}

fn range(s: &mut Segment, start: usize, end: usize) {
    s.echo_excerpt.as_mut().unwrap().start = start;
    s.echo_excerpt.as_mut().unwrap().end = end;
}

#[test]
fn reading_text_removes_utf16_edge_at_grapheme_boundaries() {
    let mut s = seg("A𠮷B");
    assert_eq!(s.raw.encode_utf16().count(), 4);
    range(&mut s, 1, 3);
    assert_eq!(s.reading_text(), "A…B");
    assert_eq!(s.display, "A𠮷B", "display/raw are never trimmed");

    let mut emoji = seg("A👩‍💻B");
    assert_eq!(emoji.raw.encode_utf16().count(), 7);
    range(&mut emoji, 1, 6);
    assert_eq!(emoji.reading_text(), "A…B");
}

#[test]
fn invalid_or_surrogate_splitting_ranges_fall_back_to_display() {
    let mut s = seg("A𠮷B");
    range(&mut s, 2, 3); // inside the surrogate pair
    assert_eq!(s.reading_text(), "A𠮷B");
    range(&mut s, 3, 1);
    assert!(s.compact_echo().is_none());
    range(&mut s, 0, 4); // cannot hide the whole row
    assert!(s.compact_echo().is_none());
    range(&mut s, 0, 9);
    assert!(s.compact_echo().is_none());

    let mut combining = seg("e\u{301}X");
    range(&mut combining, 1, 2); // would split the grapheme cluster
    assert_eq!(combining.reading_text(), "e\u{301}X");
}

#[test]
fn compact_echo_respects_protection_and_review_guards() {
    let mut s = seg("A𠮷B");
    range(&mut s, 1, 3);
    assert!(s.compact_echo().is_some());

    let mut hidden = s.clone();
    hidden.hidden_echo = true;
    assert!(hidden.compact_echo().is_none());
    assert_eq!(hidden.reading_text(), "A𠮷B");

    let mut manual = s.clone();
    manual.manual_text = Some("A改B".into());
    manual.display = "A改B".into();
    assert!(manual.compact_echo().is_none());

    let mut reviewed = s.clone();
    reviewed.echo_reviewed = Some(true);
    assert!(reviewed.protects_review());
    assert!(reviewed.compact_echo().is_none());

    let mut reviewed_false = s.clone();
    reviewed_false.echo_reviewed = Some(false);
    assert!(!reviewed_false.protects_review());
    assert!(reviewed_false.compact_echo().is_some());

    let mut pending = s.clone();
    pending.reviews = Some(vec![ReviewRef {
        id: "r1".into(),
        kind: "term".into(),
        original: "𠮷".into(),
        candidates: vec!["吉".into()],
    }]);
    assert!(pending.compact_echo().is_none());
}

#[test]
fn review_protection_covers_manual_speaker_restored_and_needs_review() {
    let base = seg("原文");
    assert!(!base.protects_review());
    for mutate in [
        |s: &mut Segment| s.manual_text = Some("改".into()),
        |s: &mut Segment| s.speaker_override = true,
        |s: &mut Segment| s.needs_review = true,
        |s: &mut Segment| s.restored = true,
        |s: &mut Segment| s.echo_reviewed = Some(true),
    ] {
        let mut s = base.clone();
        mutate(&mut s);
        assert!(s.protects_review());
    }
}
