use roxmltree::{Document, Node};
use crate::limits::{check_markdown_len, push_markdown_str};
use crate::markdown::{encode_locator_value, render_paragraph, InlineRun};
use crate::model::{Converted, FailureCode, WarningCode};
use crate::ooxml::{
    direct_child, is_element, parse_xml, validate_main_root, MainPartKind, OoxmlError, OoxmlPackage,
    Relationships, NS_PRESENTATION,
};
const NS_DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_OFFICE_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
type Res<T> = Result<T, FailureCode>;
pub struct PptxOutput {
    pub markdown: String,
    pub warnings: Vec<WarningCode>,
}
fn add(out: &mut String, text: &str) -> Res<()> {
    push_markdown_str(out, text).map_err(|_| FailureCode::Limit)
}
fn block(out: &mut String, value: &str) -> Res<()> {
    if !out.is_empty() {
        add(out, "\n\n")?;
    }
    add(out, value)
}
fn heading(file: &str, slide: u64, source: bool, notes: bool) -> Res<String> {
    let mut out = String::new();
    if source {
        let encoded = encode_locator_value(file).map_err(|_| FailureCode::Limit)?;
        let part = if notes { " part=notes" } else { "" };
        out.push_str(&format!("<!-- mf file={encoded} slide={slide}{part} -->\n"));
    }
    if notes {
        out.push_str("### Speaker notes");
    } else {
        out.push_str(&format!("## Slide {slide}"));
    }
    Ok(out)
}
fn find_descendant<'a, 'i>(
    n: Node<'a, 'i>,
    ns: &str,
    local: &str,
) -> Option<Node<'a, 'i>> {
    n.descendants().skip(1).find(|child| is_element(*child, ns, local))
}
fn collect_slide_parts(d: &Document<'_>, rels: &Relationships) -> Res<Vec<String>> {
    let root = d.root_element();
    let Some(list) = direct_child(root, NS_PRESENTATION, "sldIdLst") else {
        return Ok(Vec::new());
    };
    list.children()
        .filter(|n| is_element(*n, NS_PRESENTATION, "sldId"))
        .map(|child| {
            let id = child
                .attribute((NS_OFFICE_REL, "id"))
                .ok_or(FailureCode::InvalidOoxml)?;
            let rel = rels
                .get(id)
                .filter(|rel| rel.relationship_type().ends_with("/slide"))
                .ok_or(FailureCode::InvalidOoxml)?;
            rel.part_target().map(str::to_owned).ok_or(FailureCode::InvalidOoxml)
        })
        .collect()
}
fn walk_shapes(n: Node<'_, '_>, out: &mut String) -> Res<()> {
    for child in n.children().filter(|node| node.is_element()) {
        if is_element(child, NS_PRESENTATION, "sp") {
            let kind = placeholder_type(child);
            if matches!(kind, Some("ftr") | Some("dt") | Some("sldNum")) {
                continue;
            }
            let Some(body) = direct_child(child, NS_PRESENTATION, "txBody") else {
                continue;
            };
            let is_title = matches!(kind, Some("title") | Some("ctrTitle"));
            for (index, text) in text_blocks(body)?.into_iter().enumerate() {
                if is_title && index == 0 {
                    let value = format!("### {text}");
                    block(out, &value)?;
                } else {
                    block(out, &text)?;
                }
            }
        } else if is_element(child, NS_PRESENTATION, "grpSp") {
            walk_shapes(child, out)?;
        } else if is_element(child, NS_PRESENTATION, "graphicFrame") {
            if let Some(table) = find_descendant(child, NS_DRAWING, "tbl") {
                append_table(table, out)?;
            }
        } else if is_element(child, NS_MC, "AlternateContent") {
            walk_alternate(child, out)?;
        }
    }
    Ok(())
}
fn alternate_branches<'a, 'i>(
    node: Node<'a, 'i>,
) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children()
        .filter(|child| is_element(*child, NS_MC, "Fallback"))
        .chain(node.children().filter(|child| is_element(*child, NS_MC, "Choice")))
}
fn walk_alternate(n: Node<'_, '_>, out: &mut String) -> Res<()> {
    for branch in alternate_branches(n) {
        let mut candidate = String::new();
        walk_shapes(branch, &mut candidate)?;
        if !candidate.is_empty() {
            block(out, &candidate)?;
            return Ok(());
        }
    }
    Ok(())
}
fn placeholder_type<'a, 'i>(n: Node<'a, 'i>) -> Option<&'a str> {
    let props = direct_child(n, NS_PRESENTATION, "nvSpPr")?;
    let placeholder =
        direct_child(direct_child(props, NS_PRESENTATION, "nvPr")?, NS_PRESENTATION, "ph")?;
    placeholder.attribute("type")
}
fn text_blocks(body: Node<'_, '_>) -> Res<Vec<String>> {
    let mut blocks = Vec::new();
    let mut bytes = 0_usize;
    for paragraph in body
        .descendants()
        .filter(|node| is_element(*node, NS_DRAWING, "p"))
    {
        let mut text = String::new();
        for child in paragraph.descendants().skip(1) {
            if is_element(child, NS_DRAWING, "t") {
                text.extend(child.children().filter_map(|node| node.text()));
            } else if is_element(child, NS_DRAWING, "br") {
                text.push('\n');
            }
        }
        let run = InlineRun::plain(&text);
        let rendered = render_paragraph(&[run]).map_err(|_| FailureCode::Limit)?;
        if rendered.is_empty() {
            continue;
        }
        bytes = bytes.checked_add(rendered.len()).ok_or(FailureCode::Limit)?;
        check_markdown_len(bytes).map_err(|_| FailureCode::Limit)?;
        blocks.push(rendered);
    }
    Ok(blocks)
}
fn append_table(table: Node<'_, '_>, out: &mut String) -> Res<()> {
    let rows: Vec<Vec<_>> = table
        .children()
        .filter(|node| is_element(*node, NS_DRAWING, "tr"))
        .map(|row| {
            row.children()
                .filter(|node| is_element(*node, NS_DRAWING, "tc"))
                .collect()
        })
        .collect();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    if width == 0 {
        return Ok(());
    }
    let mut md = String::new();
    for (index, cells) in rows.iter().enumerate() {
        if index > 0 {
            add(&mut md, "\n")?;
        }
        add(&mut md, "|")?;
        for cell in cells {
            let value = render_cell(*cell)?;
            add(&mut md, &format!(" {value} |"))?;
        }
        for _ in cells.len()..width {
            add(&mut md, "  |")?;
        }
        if index == 0 {
            add(&mut md, "\n|")?;
            for _ in 0..width {
                add(&mut md, " --- |")?;
            }
        }
    }
    block(out, &md)
}
fn render_cell(cell: Node<'_, '_>) -> Res<String> {
    if xml_true(cell.attribute("hMerge")) || xml_true(cell.attribute("vMerge")) {
        return Ok(String::new());
    }
    let body = direct_child(cell, NS_DRAWING, "txBody")
        .or_else(|| find_descendant(cell, NS_DRAWING, "txBody"));
    let Some(body) = body else {
        return Ok(String::new());
    };
    let mut joined = String::new();
    for value in text_blocks(body)? {
        if !joined.is_empty() {
            add(&mut joined, "<br>")?;
        }
        add(&mut joined, &value)?;
    }
    let pipes = joined.matches('|').count();
    let length = joined.len().checked_add(pipes).ok_or(FailureCode::Limit)?;
    check_markdown_len(length).map_err(|_| FailureCode::Limit)?;
    Ok(joined.replace('|', "\\|"))
}
fn xml_true(value: Option<&str>) -> bool {
    value.is_some_and(|v| {
        v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on")
    })
}
fn load_notes(
    package: &mut OoxmlPackage,
    slide_part: &str,
) -> Res<(Option<Vec<String>>, bool)> {
    let rels = match package.read_relationships_optional(slide_part) {
        Ok(Some(value)) => value,
        Ok(None) => return Ok((None, false)),
        Err(OoxmlError::Limit) => return Err(FailureCode::Limit),
        Err(_) => return Ok((None, true)),
    };
    let Some(rel) = rels
        .iter()
        .find(|r| r.relationship_type().ends_with("/notesSlide"))
    else {
        return Ok((None, false));
    };
    let Some(target) = rel.part_target() else {
        return Ok((None, true));
    };
    let text = match package.read_part_text(target) {
        Ok(value) => value,
        Err(OoxmlError::Limit) => return Err(FailureCode::Limit),
        Err(_) => return Ok((None, true)),
    };
    let document = match parse_xml(&text) {
        Ok(document) => document,
        Err(OoxmlError::Limit) => return Err(FailureCode::Limit),
        Err(_) => return Ok((None, true)),
    };
    let root = document.root_element();
    if !is_element(root, NS_PRESENTATION, "notes") {
        return Ok((None, true));
    }
    let Some(tree) = direct_child(root, NS_PRESENTATION, "cSld")
        .and_then(|common| direct_child(common, NS_PRESENTATION, "spTree"))
    else {
        return Ok((None, true));
    };
    let mut paragraphs = Vec::new();
    collect_notes(tree, &mut paragraphs)?;
    if paragraphs.is_empty() {
        Ok((None, false))
    } else {
        Ok((Some(paragraphs), false))
    }
}
fn collect_notes(node: Node<'_, '_>, out: &mut Vec<String>) -> Res<()> {
    for child in node.children().filter(|n| n.is_element()) {
        if is_element(child, NS_PRESENTATION, "sp") {
            if placeholder_type(child) != Some("body") {
                continue;
            }
            let Some(body) = direct_child(child, NS_PRESENTATION, "txBody") else {
                continue;
            };
            for value in text_blocks(body)? {
                out.push(value);
            }
        } else if is_element(child, NS_PRESENTATION, "grpSp") {
            collect_notes(child, out)?;
        } else if is_element(child, NS_MC, "AlternateContent") {
            for branch in alternate_branches(child) {
                let before = out.len();
                collect_notes(branch, out)?;
                if out.len() != before {
                    break;
                }
            }
        }
    }
    Ok(())
}
fn convert_internal(
    bytes: Vec<u8>,
    file: &str,
    include_source: bool,
    include_notes: bool,
) -> Result<PptxOutput, FailureCode> {
    let mut package = OoxmlPackage::new(bytes)?;
    let main_part = MainPartKind::Presentation.part_path();
    let slides = {
        let text = package.read_part_text(main_part)?;
        let document = parse_xml(&text)?;
        validate_main_root(&document, MainPartKind::Presentation)?;
        let relationships = package.read_relationships(main_part)?;
        collect_slide_parts(&document, &relationships)?
    };
    let mut markdown = String::new();
    let mut notes_warned = false;
    for (index, slide_part) in slides.iter().enumerate() {
        let number = u64::try_from(index).map_err(|_| FailureCode::Limit)? + 1;
        if index > 0 {
            block(&mut markdown, "---")?;
        }
        let slide_heading = heading(file, number, include_source, false)?;
        block(&mut markdown, &slide_heading)?;
        {
            let text = package.read_part_text(slide_part)?;
            let document = parse_xml(&text)?;
            let root = document.root_element();
            if !is_element(root, NS_PRESENTATION, "sld") {
                return Err(FailureCode::InvalidOoxml);
            }
            let common =
                direct_child(root, NS_PRESENTATION, "cSld").ok_or(FailureCode::InvalidOoxml)?;
            let tree =
                direct_child(common, NS_PRESENTATION, "spTree").ok_or(FailureCode::InvalidOoxml)?;
            walk_shapes(tree, &mut markdown)?;
        }
        if include_notes {
            let (paragraphs, degraded) = load_notes(&mut package, slide_part)?;
            notes_warned |= degraded;
            if let Some(paragraphs) = paragraphs {
                let notes_heading = heading(file, number, include_source, true)?;
                block(&mut markdown, &notes_heading)?;
                for paragraph in paragraphs {
                    block(&mut markdown, &paragraph)?;
                }
            }
        }
    }
    if !markdown.is_empty() {
        add(&mut markdown, "\n")?;
    }
    let mut warnings: Vec<_> = notes_warned
        .then_some(WarningCode::Notes)
        .into_iter()
        .collect();
    if markdown.is_empty() {
        warnings.push(WarningCode::Empty);
    }
    Ok(PptxOutput { markdown, warnings })
}
pub fn convert(
    bytes: &[u8],
    file: &str,
    include_source: bool,
    no_notes: bool,
) -> Result<Converted, FailureCode> {
    let output = convert_pptx(bytes.to_vec(), file, !include_source, no_notes)?;
    Ok(Converted {
        markdown: output.markdown,
        warnings: output.warnings.into_iter().collect(),
    })
}
pub fn convert_pptx(
    bytes: Vec<u8>,
    file: &str,
    no_source: bool,
    no_notes: bool,
) -> Result<PptxOutput, FailureCode> {
    convert_internal(bytes, file, !no_source, !no_notes)
}
