mod common;

use std::collections::BTreeMap;

use common::{
    decode_text, derive_pptx_missing_notes, derive_pptx_missing_slide, encode_text,
    expected_markdown_path, fixture_path, read_bytes, read_text, read_zip_parts, run_markflash_in,
    temp_workspace, write_file, write_zip_parts, TempWorkspace, ZipParts,
};
use roxmltree::Document;

const NS_PRESENTATION: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const NS_OFFICE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

const SUCCESS_STDERR: &str = "summary total=1 ok=1 warned=0 skipped=0 failed=0\n";
const NOTES_WARNING_STDERR: &str =
    "WARN NOTES talk.pptx\nsummary total=1 ok=1 warned=1 skipped=0 failed=0\n";
const MISSING_SLIDE_STDERR: &str =
    "FAIL INVALID_OOXML talk.pptx\nsummary total=1 ok=0 warned=0 skipped=0 failed=1\n";
const EMPTY_SLIDE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cSld><p:spTree/></p:cSld></p:sld>"#;

fn install_talk(workspace: &TempWorkspace) {
    let destination = workspace.join("talk.pptx");
    write_file(&destination, &read_bytes(&fixture_path("talk.pptx")));
}

fn split_talk_slides(markdown: &str) -> (&str, &str) {
    let (first, second) = markdown
        .split_once("\n\n---\n\n")
        .expect("talk fixture expected output should contain one slide separator");
    (
        first,
        second
            .strip_suffix('\n')
            .expect("talk fixture expected output should end with LF"),
    )
}

fn expected_with_swapped_slides() -> String {
    let baseline = read_text(&expected_markdown_path("talk.pptx"));
    let (first_slide, second_slide) = split_talk_slides(&baseline);

    let swap_slide_numbers = |slide: &str| {
        slide
            .replace("slide=1", "slide=__SLIDE_ONE__")
            .replace("slide=2", "slide=__SLIDE_TWO__")
            .replace("## Slide 1", "## Slide __SLIDE_ONE__")
            .replace("## Slide 2", "## Slide __SLIDE_TWO__")
            .replace("__SLIDE_ONE__", "2")
            .replace("__SLIDE_TWO__", "1")
    };

    let new_first = swap_slide_numbers(second_slide);
    let new_second = swap_slide_numbers(first_slide);
    format!("{new_first}\n\n---\n\n{new_second}\n")
}

fn expected_without_notes() -> String {
    let baseline = read_text(&expected_markdown_path("talk.pptx"));
    let (first_slide, second_slide) = split_talk_slides(&baseline);

    let marker = "<!-- mf file=talk.pptx slide=1 part=notes -->";
    let marker_position = first_slide
        .find(marker)
        .expect("talk fixture expected output should contain a notes locator");
    let kept = first_slide[..marker_position].trim_end_matches('\n');
    format!("{kept}\n\n---\n\n{second_slide}\n")
}

fn expected_with_empty_second_slide() -> String {
    let baseline = read_text(&expected_markdown_path("talk.pptx"));
    let (first_slide, _) = split_talk_slides(&baseline);
    format!(
        "{first_slide}\n\n---\n\n<!-- mf file=talk.pptx slide=2 -->\n## Slide 2\n"
    )
}

fn notes_parts(parts: &ZipParts) -> Vec<String> {
    parts
        .keys()
        .filter(|name| {
            name.starts_with("ppt/notesSlides/")
                && name.ends_with(".xml")
                && !name.contains("/_rels/")
        })
        .cloned()
        .collect()
}

fn truncate_xml(bytes: &[u8]) -> Vec<u8> {
    let (text, encoding) = decode_text(bytes);
    let mut cut = text.len() / 2;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    assert!(cut > 0, "notes XML is unexpectedly short");
    encode_text(&text[..cut], encoding)
}

fn slide_parts_in_order(parts: &ZipParts) -> Vec<String> {
    let presentation_bytes = parts
        .get("ppt/presentation.xml")
        .expect("talk fixture is missing ppt/presentation.xml");
    let (presentation, _) = decode_text(presentation_bytes);
    let presentation_document =
        Document::parse(&presentation).expect("presentation.xml should be valid XML");

    let relationships_bytes = parts
        .get("ppt/_rels/presentation.xml.rels")
        .expect("talk fixture is missing presentation relationships");
    let (relationships, _) = decode_text(relationships_bytes);
    let relationships_document =
        Document::parse(&relationships).expect("presentation relationships should be valid XML");

    let targets: BTreeMap<&str, &str> = relationships_document
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "Relationship")
        .filter_map(|node| Some((node.attribute("Id")?, node.attribute("Target")?)))
        .collect();

    let mut slide_parts = Vec::new();
    for node in presentation_document.descendants() {
        if !node.is_element()
            || node.tag_name().name() != "sldId"
            || node.tag_name().namespace() != Some(NS_PRESENTATION)
        {
            continue;
        }

        let relationship_id = node
            .attribute((NS_OFFICE_REL, "id"))
            .expect("sldId element has no relationship id");
        let target = targets
            .get(relationship_id)
            .copied()
            .unwrap_or_else(|| {
                panic!("relationship {relationship_id} is missing from presentation.xml.rels")
            });
        slide_parts.push(resolve_package_target("ppt", target));
    }

    assert_eq!(
        slide_parts.len(),
        2,
        "talk fixture should contain exactly two slides"
    );
    slide_parts
}

fn resolve_package_target(base_directory: &str, target: &str) -> String {
    let mut segments: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        base_directory
            .split('/')
            .filter(|segment| !segment.is_empty())
            .collect()
    };

    for segment in target.trim_start_matches('/').split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }

    segments.join("/")
}

fn swap_sld_id_elements(xml: &str) -> String {
    let ranges = start_tag_ranges(xml, "sldId");
    assert_eq!(
        ranges.len(),
        2,
        "presentation should contain exactly two sldId elements"
    );

    let (first_start, first_end) = ranges[0];
    let (second_start, second_end) = ranges[1];

    let mut swapped = String::with_capacity(xml.len());
    swapped.push_str(&xml[..first_start]);
    swapped.push_str(&xml[second_start..second_end]);
    swapped.push_str(&xml[first_end..second_start]);
    swapped.push_str(&xml[first_start..first_end]);
    swapped.push_str(&xml[second_end..]);
    swapped
}

fn start_tag_ranges(xml: &str, local_name: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut position = 0usize;

    while let Some(relative) = xml[position..].find('<') {
        let start = position + relative;
        let rest = &xml[start..];

        if rest.starts_with("<!--") {
            let end = rest
                .find("-->")
                .expect("unterminated XML comment in presentation");
            position = start + end + 3;
        } else if rest.starts_with("<![CDATA[") {
            let end = rest
                .find("]]>")
                .expect("unterminated CDATA section in presentation");
            position = start + end + 3;
        } else if rest.starts_with("<?") {
            let end = rest
                .find("?>")
                .expect("unterminated processing instruction in presentation");
            position = start + end + 2;
        } else if rest.starts_with("</") {
            position = find_tag_end(xml, start + 2) + 1;
        } else if rest.starts_with("<!") {
            position = find_tag_end(xml, start + 2) + 1;
        } else {
            let end = find_tag_end(xml, start + 1);
            let inside = &xml[start + 1..end];
            let name_end = inside
                .find(|character: char| character.is_ascii_whitespace() || character == '/')
                .unwrap_or(inside.len());
            let qualified_name = &inside[..name_end];
            let local = qualified_name
                .rsplit_once(':')
                .map_or(qualified_name, |(_, local)| local);

            if local == local_name {
                ranges.push((start, end + 1));
            }
            position = end + 1;
        }
    }

    ranges
}

fn find_tag_end(xml: &str, from: usize) -> usize {
    let bytes = xml.as_bytes();
    let mut quote = None;
    let mut index = from;

    while index < bytes.len() {
        let byte = bytes[index];
        if let Some(active_quote) = quote {
            if byte == active_quote {
                quote = None;
            }
        } else if byte == b'"' || byte == b'\'' {
            quote = Some(byte);
        } else if byte == b'>' {
            return index;
        }
        index += 1;
    }

    panic!("unterminated XML tag in presentation");
}

#[test]
fn fixture_uses_presentation_relationship_order() {
    let workspace = temp_workspace();
    install_talk(&workspace);

    let run = run_markflash_in(workspace.path(), ["talk.pptx"]);
    run.assert_code(0);
    assert_eq!(
        run.stdout,
        read_bytes(&expected_markdown_path("talk.pptx"))
    );
    assert_eq!(run.stderr_utf8(), SUCCESS_STDERR);

    let output = run.stdout_utf8();
    let slide1 = output.find("## Slide 1").expect("missing Slide 1 heading");
    let title = output.find("### 开场").expect("missing first slide title");
    let notes_heading = output
        .find("### Speaker notes")
        .expect("missing speaker notes heading");
    let notes_text = output
        .find("提醒停顿")
        .expect("missing speaker notes body");
    let slide2 = output.find("## Slide 2").expect("missing Slide 2 heading");

    assert!(slide1 < title);
    assert!(title < notes_heading);
    assert!(notes_heading < notes_text);
    assert!(notes_text < slide2);
    assert_eq!(output.matches("### Speaker notes").count(), 1);
}

#[test]
fn swapped_slide_ids_render_in_relationship_order() {
    let workspace = temp_workspace();
    let source = fixture_path("talk.pptx");
    let mut parts = read_zip_parts(&source);

    let (presentation, encoding) = decode_text(
        parts
            .get("ppt/presentation.xml")
            .expect("talk fixture is missing ppt/presentation.xml"),
    );
    let swapped = swap_sld_id_elements(&presentation);
    parts.insert(
        "ppt/presentation.xml".to_owned(),
        encode_text(&swapped, encoding),
    );

    let destination = workspace.join("talk.pptx");
    write_zip_parts(&destination, &parts);

    let run = run_markflash_in(workspace.path(), ["talk.pptx"]);
    run.assert_code(0);
    assert_eq!(run.stderr_utf8(), SUCCESS_STDERR);

    let expected = expected_with_swapped_slides();
    assert_eq!(run.stdout_utf8(), expected.as_str());

    let output = run.stdout_utf8();
    let slide1 = output.find("## Slide 1").expect("missing Slide 1 heading");
    let slide2 = output.find("## Slide 2").expect("missing Slide 2 heading");
    let title = output.find("### 开场").expect("missing first slide title");
    let notes_heading = output
        .find("### Speaker notes")
        .expect("missing speaker notes heading");

    assert!(slide1 < slide2);
    assert!(
        output[slide1..slide2].contains('|'),
        "the reordered first slide should contain the original second slide table"
    );
    assert!(slide2 < title);
    assert!(slide2 < notes_heading);
}

#[test]
fn missing_notes_part_degrades_with_warning() {
    let workspace = temp_workspace();
    let destination = workspace.join("talk.pptx");
    let removed = derive_pptx_missing_notes(&fixture_path("talk.pptx"), &destination);
    assert!(removed > 0, "fixture should contain at least one notes slide");

    let run = run_markflash_in(workspace.path(), ["talk.pptx"]);
    run.assert_code(0);
    assert_eq!(run.stderr_utf8(), NOTES_WARNING_STDERR);

    let expected = expected_without_notes();
    assert_eq!(run.stdout_utf8(), expected.as_str());
}

#[test]
fn truncated_notes_part_degrades_with_warning() {
    let workspace = temp_workspace();
    let source = fixture_path("talk.pptx");
    let mut parts = read_zip_parts(&source);
    let targets = notes_parts(&parts);
    assert!(!targets.is_empty(), "fixture should contain a notes slide");

    for target in targets {
        let original = parts
            .get(&target)
            .expect("notes part disappeared while collecting names");
        let truncated = truncate_xml(original);
        parts.insert(target, truncated);
    }

    let destination = workspace.join("talk.pptx");
    write_zip_parts(&destination, &parts);

    let run = run_markflash_in(workspace.path(), ["talk.pptx"]);
    run.assert_code(0);
    assert_eq!(run.stderr_utf8(), NOTES_WARNING_STDERR);

    let expected = expected_without_notes();
    assert_eq!(run.stdout_utf8(), expected.as_str());
}

#[test]
fn empty_slide_keeps_heading_without_warning() {
    let workspace = temp_workspace();
    let source = fixture_path("talk.pptx");
    let mut parts = read_zip_parts(&source);
    let slides = slide_parts_in_order(&parts);
    assert_eq!(slides.len(), 2);

    parts.insert(
        slides[1].clone(),
        EMPTY_SLIDE_XML.as_bytes().to_vec(),
    );

    let destination = workspace.join("talk.pptx");
    write_zip_parts(&destination, &parts);

    let run = run_markflash_in(workspace.path(), ["talk.pptx"]);
    run.assert_code(0);
    assert_eq!(run.stderr_utf8(), SUCCESS_STDERR);

    let expected = expected_with_empty_second_slide();
    assert_eq!(run.stdout_utf8(), expected.as_str());
}

#[test]
fn missing_body_slide_part_fails_without_output() {
    let workspace = temp_workspace();
    let destination = workspace.join("talk.pptx");
    let removed = derive_pptx_missing_slide(&fixture_path("talk.pptx"), &destination);
    assert!(
        removed.starts_with("ppt/slides/"),
        "unexpected removed slide part: {removed}"
    );

    let run = run_markflash_in(workspace.path(), ["talk.pptx", "-o", "out.md"]);
    run.assert_code(1);
    run.assert_stdout_empty();
    assert_eq!(run.stderr_utf8(), MISSING_SLIDE_STDERR);
    assert!(
        !workspace.join("out.md").exists(),
        "failed conversion must not leave a target Markdown file"
    );
}
