use bigtext_core::json_lex::Kind;
use bigtext_core::{Cancel, Document, Source, Syntax};

#[test]
fn a_cut_keyword_keeps_its_colour() {
    let text = r#"{"k":false,"n":-12.5}"#;
    let source = Source::from_vec(text.as_bytes().to_vec());
    let document = Document::open(source, Syntax::Json, &Cancel::new()).unwrap();
    for start in 5..10 {
        let (display, spans) = document.slice(0, start..12);
        let (range, kind) = &spans[0];
        assert_eq!(*kind, Kind::Keyword, "from {start}");
        assert_eq!(&display.text[range.clone()], &text[start as usize..10]);
    }
    let (display, spans) = document.slice(0, 17..20);
    assert_eq!(
        (&display.text[spans[0].0.clone()], spans[0].1),
        ("2.5", Kind::Number)
    );
}
