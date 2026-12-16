use std::collections::{BTreeMap, HashMap};
use std::io::Cursor;
use roxmltree::{Document, Node};
use zip::{CompressionMethod, ZipArchive};
use crate::encoding::decode_text;
use crate::limits::{
    read_xml_part, CountedReadError, PackageBudget, MAX_INPUT_BYTES, MAX_RECURSION_DEPTH,
};
use crate::model::FailureCode;
pub const NS_RELATIONSHIPS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
pub const NS_CONTENT_TYPES: &str =
    "http://schemas.openxmlformats.org/package/2006/content-types";
pub const NS_WORDPROCESSING: &str =
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub const NS_SPREADSHEET: &str =
    "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub const NS_PRESENTATION: &str =
    "http://schemas.openxmlformats.org/presentationml/2006/main";
const OOXML_PREFIX: &str = "application/vnd.openxmlformats-officedocument.";
const PKG_PREFIX: &str = "application/vnd.openxmlformats-package.";
const CT_DOC: &str = "wordprocessingml.document.main+xml";
const CT_STY: &str = "wordprocessingml.styles+xml";
const CT_NUM: &str = "wordprocessingml.numbering+xml";
const CT_WB: &str = "spreadsheetml.sheet.main+xml";
const CT_SHEET: &str = "spreadsheetml.worksheet+xml";
const CT_SS: &str = "spreadsheetml.sharedstrings+xml";
const CT_PRES: &str = "presentationml.presentation.main+xml";
const CT_SLIDE: &str = "presentationml.slide+xml";
const CT_NOTES: &str = "presentationml.notesslide+xml";
const CT_REL: &str = "relationships+xml";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OoxmlError {
    Invalid,
    MissingPart,
    InvalidPath,
    Encoding,
    Limit,
}
impl From<OoxmlError> for FailureCode {
    fn from(error: OoxmlError) -> Self {
        match error {
            OoxmlError::Encoding => Self::Encoding,
            OoxmlError::Limit => Self::Limit,
            _ => Self::InvalidOoxml,
        }
    }
}
pub type OoxmlResult<T> = Result<T, OoxmlError>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainPartKind {
    Document,
    Workbook,
    Presentation,
}
impl MainPartKind {
    pub const fn part_path(self) -> &'static str {
        match self {
            Self::Document => "word/document.xml",
            Self::Workbook => "xl/workbook.xml",
            Self::Presentation => "ppt/presentation.xml",
        }
    }
}
pub struct OoxmlPackage {
    archive: ZipArchive<Cursor<Vec<u8>>>,
    entries: HashMap<String, String>,
    budget: PackageBudget,
    defaults: HashMap<String, String>,
    overrides: HashMap<String, String>,
    expectations: HashMap<String, &'static str>,
}
impl OoxmlPackage {
    pub fn new(bytes: Vec<u8>) -> OoxmlResult<Self> {
        if u64::try_from(bytes.len()).map_err(|_| OoxmlError::Limit)? > MAX_INPUT_BYTES {
            return Err(OoxmlError::Limit);
        }
        let archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| OoxmlError::Invalid)?;
        let mut entries = HashMap::new();
        for name in archive.file_names() {
            if name.ends_with('/') {
                continue;
            }
            let canonical = normalize_package_path(name).ok_or(OoxmlError::Invalid)?;
            let key = canonical.to_ascii_lowercase();
            if entries.insert(key, name.to_owned()).is_some() {
                return Err(OoxmlError::Invalid);
            }
        }
        let mut package = Self {
            archive,
            entries,
            budget: PackageBudget::new(),
            defaults: HashMap::new(),
            overrides: HashMap::new(),
            expectations: HashMap::new(),
        };
        package.load_content_types()?;
        Ok(package)
    }
    pub fn read_part_text(&mut self, part: &str) -> OoxmlResult<String> {
        let canonical = normalize_package_path(part).ok_or(OoxmlError::InvalidPath)?;
        let key = canonical.to_ascii_lowercase();
        if !self.entries.contains_key(&key) {
            return Err(OoxmlError::MissingPart);
        }
        self.validate_content_type(&canonical)?;
        let bytes = self.read_raw_part_bytes(&canonical)?;
        decode_text(&bytes).map_err(|_| OoxmlError::Encoding)
    }
    pub fn read_relationships(
        &mut self,
        source_part: &str,
    ) -> OoxmlResult<Relationships> {
        let source = canonical_source_part(source_part)?;
        let path = if source.is_empty() {
            "_rels/.rels".to_owned()
        } else if let Some((directory, name)) = source.rsplit_once('/') {
            format!("{directory}/_rels/{name}.rels")
        } else {
            format!("_rels/{source}.rels")
        };
        let text = self.read_part_text(&path)?;
        let relationships = parse_relationships(&parse_xml(&text)?, &source)?;
        self.record_relationship_expectations(&relationships);
        Ok(relationships)
    }
    pub fn read_relationships_optional(
        &mut self,
        part: &str,
    ) -> OoxmlResult<Option<Relationships>> {
        match self.read_relationships(part) {
            Err(OoxmlError::MissingPart) => Ok(None),
            value => value.map(Some),
        }
    }
    fn load_content_types(&mut self) -> OoxmlResult<()> {
        let bytes = self.read_raw_part_bytes("[Content_Types].xml")?;
        let text = decode_text(&bytes).map_err(|_| OoxmlError::Encoding)?;
        let document = parse_xml(&text)?;
        let root = document.root_element();
        if !is_element(root, NS_CONTENT_TYPES, "Types") {
            return Err(OoxmlError::Invalid);
        }
        for node in root.children().filter(Node::is_element) {
            let (default, key) =
                if is_element(node, NS_CONTENT_TYPES, "Default") {
                    let value = required_attr(node, "Extension")?;
                    let extension =
                        value.trim_start_matches('.').to_ascii_lowercase();
                    if extension.is_empty() {
                        return Err(OoxmlError::Invalid);
                    }
                    (true, extension)
                } else if is_element(node, NS_CONTENT_TYPES, "Override") {
                    let name = required_attr(node, "PartName")?;
                    let path =
                        normalize_package_path(name).ok_or(OoxmlError::Invalid)?;
                    (false, path.to_ascii_lowercase())
                } else {
                    continue;
                };
            let value = required_attr(node, "ContentType")?.to_owned();
            let map = if default {
                &mut self.defaults
            } else {
                &mut self.overrides
            };
            if map.insert(key, value).is_some() {
                return Err(OoxmlError::Invalid);
            }
        }
        Ok(())
    }
    fn validate_content_type(&self, canonical: &str) -> OoxmlResult<()> {
        let key = canonical.to_ascii_lowercase();
        let name = key.rsplit('/').next().ok_or(OoxmlError::Invalid)?;
        let (_, extension) = name.rsplit_once('.').ok_or(OoxmlError::Invalid)?;
        let content_type = self
            .overrides
            .get(&key)
            .or_else(|| self.defaults.get(extension))
            .ok_or(OoxmlError::Invalid)?;
        let base = content_type.split(';').next().unwrap_or("").trim();
        let lower = base.to_ascii_lowercase();
        let kind = lower
            .strip_prefix(OOXML_PREFIX)
            .or_else(|| lower.strip_prefix(PKG_PREFIX));
        let expected = expected_content_type(canonical);
        let related = self.expectations.get(&key).copied();
        if expected.is_some_and(|value| kind != Some(value))
            || related.is_some_and(|value| kind != Some(value))
        {
            return Err(OoxmlError::Invalid);
        }
        Ok(())
    }
    fn record_relationship_expectations(&mut self, relationships: &Relationships) {
        for relationship in relationships.iter() {
            let (Some(expected), Some(target)) = (
                relationship_target_content_type(relationship.relationship_type()),
                relationship.part_target(),
            ) else {
                continue;
            };
            let key = target.to_ascii_lowercase();
            let conflict = self
                .expectations
                .get(&key)
                .is_some_and(|old| !old.eq_ignore_ascii_case(expected));
            let _ = self
                .expectations
                .insert(key, if conflict { "" } else { expected });
        }
    }
    fn read_raw_part_bytes(&mut self, canonical: &str) -> OoxmlResult<Vec<u8>> {
        let key = canonical.to_ascii_lowercase();
        let Some(original) = self.entries.get(&key).cloned() else {
            return Err(OoxmlError::MissingPart);
        };
        let mut file = self.archive.by_name(&original).map_err(|_| OoxmlError::Invalid)?;
        if !matches!(
            file.compression(),
            CompressionMethod::Stored | CompressionMethod::Deflated
        ) {
            return Err(OoxmlError::Invalid);
        }
        match read_xml_part(&mut file, &mut self.budget) {
            Ok(bytes) => Ok(bytes),
            Err(CountedReadError::Limit) => Err(OoxmlError::Limit),
            Err(CountedReadError::Io(_)) => Err(OoxmlError::Invalid),
        }
    }
}
fn required_attr<'a>(node: Node<'a, '_>, name: &str) -> OoxmlResult<&'a str> {
    node.attribute(name).map(str::trim).filter(|value| !value.is_empty()).ok_or(OoxmlError::Invalid)
}
fn relationship_target_content_type(kind: &str) -> Option<&'static str> {
    match kind.rsplit('/').next()? {
        "styles" => Some(CT_STY),
        "numbering" => Some(CT_NUM),
        "worksheet" => Some(CT_SHEET),
        "sharedStrings" => Some(CT_SS),
        "slide" => Some(CT_SLIDE),
        "notesSlide" => Some(CT_NOTES),
        _ => None,
    }
}
fn expected_content_type(part: &str) -> Option<&'static str> {
    let lower = part.to_ascii_lowercase();
    if lower == "_rels/.rels"
        || (lower.ends_with(".rels") && lower.contains("/_rels/"))
    {
        return Some(CT_REL);
    }
    let xml = lower.ends_with(".xml") && !lower.contains("/_rels/");
    match lower.as_str() {
        "word/document.xml" => Some(CT_DOC),
        "word/styles.xml" => Some(CT_STY),
        "word/numbering.xml" => Some(CT_NUM),
        "xl/workbook.xml" => Some(CT_WB),
        "xl/sharedstrings.xml" => Some(CT_SS),
        "ppt/presentation.xml" => Some(CT_PRES),
        _ if xml && lower.starts_with("xl/worksheets/") => Some(CT_SHEET),
        _ if xml && lower.starts_with("ppt/slides/") => Some(CT_SLIDE),
        _ if xml && lower.starts_with("ppt/notesslides/") => Some(CT_NOTES),
        _ => None,
    }
}
fn depth_ok(node: Node<'_, '_>, depth: usize) -> bool {
    depth <= MAX_RECURSION_DEPTH
        && node.children().filter(Node::is_element).all(|child| depth_ok(child, depth + 1))
}
pub fn parse_xml(text: &str) -> OoxmlResult<Document<'_>> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: false,
        ..roxmltree::ParsingOptions::default()
    };
    let document = Document::parse_with_options(text, options)
        .map_err(|_| OoxmlError::Invalid)?;
    if !depth_ok(document.root_element(), 1) {
        return Err(OoxmlError::Limit);
    }
    Ok(document)
}
pub fn is_element(node: Node<'_, '_>, namespace: &str, local_name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == local_name
        && node.tag_name().namespace() == Some(namespace)
}
pub(crate) fn direct_child<'a, 'input: 'a>(
    parent: Node<'a, 'input>,
    namespace: &str,
    local_name: &str,
) -> Option<Node<'a, 'input>> {
    parent
        .children()
        .find(|child| is_element(*child, namespace, local_name))
}
pub fn validate_main_root(
    document: &Document<'_>,
    kind: MainPartKind,
) -> OoxmlResult<()> {
    let (namespace, root) = match kind {
        MainPartKind::Document => (NS_WORDPROCESSING, "document"),
        MainPartKind::Workbook => (NS_SPREADSHEET, "workbook"),
        MainPartKind::Presentation => (NS_PRESENTATION, "presentation"),
    };
    if is_element(document.root_element(), namespace, root) {
        Ok(())
    } else {
        Err(OoxmlError::Invalid)
    }
}
fn canonical_source_part(source_part: &str) -> OoxmlResult<String> {
    if source_part.is_empty() {
        return Ok(String::new());
    }
    normalize_package_path(source_part).ok_or(OoxmlError::InvalidPath)
}
fn normalize_package_path(raw: &str) -> Option<String> {
    let body = raw.strip_prefix('/').unwrap_or(raw);
    if body.is_empty() || raw.contains('\\') {
        return None;
    }
    let mut segments = Vec::new();
    for segment in body.split('/') {
        match segment {
            "." => {}
            ".." => drop(segments.pop()?),
            value if value.is_empty() || value.chars().any(char::is_control) => return None,
            value => segments.push(value),
        }
    }
    (!segments.is_empty()).then(|| segments.join("/"))
}
fn resolve_part_target(source: &str, target: &str) -> Option<String> {
    let path = target
        .split(|ch| ch == '#' || ch == '?')
        .next()
        .unwrap_or("");
    if path.is_empty() || path.starts_with("//") || path.contains('\\') {
        return None;
    }
    let head = path.split('/').next().unwrap_or(path);
    if let Some((scheme, _)) = head.split_once(':') {
        let mut chars = scheme.chars();
        let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        if valid {
            return None;
        }
    }
    let dir = source.rsplit_once('/').map_or("", |(dir, _)| dir);
    let combined = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{dir}/{path}")
    };
    normalize_package_path(&combined)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship(String, String, bool, Option<String>);
impl Relationship {
    pub fn relationship_type(&self) -> &str {
        &self.0
    }
    pub fn part_target(&self) -> Option<&str> {
        self.3.as_deref()
    }
    pub fn hyperlink_target(&self) -> Option<&str> {
        (self.2 && self.0.ends_with("/hyperlink")).then_some(self.1.as_str())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Relationships(BTreeMap<String, Relationship>);
impl Relationships {
    pub fn get(&self, id: &str) -> Option<&Relationship> {
        self.0.get(id)
    }
    pub fn iter(&self) -> impl Iterator<Item = &Relationship> {
        self.0.values()
    }
}
pub fn parse_relationships(
    document: &Document<'_>,
    source: &str,
) -> OoxmlResult<Relationships> {
    let root = document.root_element();
    if !is_element(root, NS_RELATIONSHIPS, "Relationships") {
        return Err(OoxmlError::Invalid);
    }
    let source = canonical_source_part(source)?;
    let mut entries = BTreeMap::new();
    for node in root
        .children()
        .filter(|node| is_element(*node, NS_RELATIONSHIPS, "Relationship"))
    {
        let Some(id) = node.attribute("Id").filter(|value| !value.is_empty())
        else {
            continue;
        };
        let kind = node.attribute("Type").unwrap_or("").to_owned();
        let target = node.attribute("Target").unwrap_or("").to_owned();
        let mode = node.attribute("TargetMode");
        let external = mode == Some("External");
        let internal = matches!(mode, None | Some("Internal"));
        let part = if internal { resolve_part_target(&source, &target) } else { None };
        let valid = external || (internal && (part.is_some() || target.starts_with('#')));
        let relationship = Relationship(kind, target, valid, part);
        if entries.insert(id.to_owned(), relationship).is_some() {
            return Err(OoxmlError::Invalid);
        }
    }
    Ok(Relationships(entries))
}
