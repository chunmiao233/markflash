# markflash

**An independent Rust alternative to Microsoft MarkItDown for five local file formats. One binary. No Python.**

`markflash` is for people who need to hand local office material to an LLM. Each platform ships one executable and runs offline—no Python and no Office installation. One command converts a single file or processes an entire directory tree in parallel. The default output is Markdown that can be traced back to the source file and source positions. The scope is deliberately limited to DOCX, XLSX, PPTX, HTML, and CSV. It extracts body text and preserves common structure such as headings, lists, and tables; images are not emitted and page layout is not reproduced. It does not attempt byte-for-byte parity with upstream.

| | markflash | Microsoft MarkItDown |
| --- | --- | --- |
| Implementation | Stable Rust, single native executable | Python |
| Runtime | Offline; no Python, Office, browser, or external converter process | Requires a Python environment |
| Formats | Exactly DOCX, XLSX, PPTX, HTML, and CSV | Broader upstream project scope |
| Output | Markdown with source locators for common structure (headings, lists, tables); images are not emitted | Upstream-defined behavior |
| Compatibility goal | Independent implementation; not byte-for-byte identical to upstream | Reference implementation |

## 中文介绍

markflash 是用 Rust 编写的命令行工具，能把本地办公文档、网页和表格转成 Markdown。它对标 Microsoft MarkItDown，支持的格式更少，聚焦 DOCX、XLSX、PPTX、HTML 和 CSV 五种常用输入。一个可执行文件就能离线运行，无需安装 Python 或 Office。转换 Word 周报时，标题层级、粗体、斜体、链接、列表和表格都会保留。Excel 工作簿按工作表分节，标明原始单元格范围和行列坐标。PowerPoint 按页输出，默认带上演讲者备注，分享前记得检查备注内容。处理本地网页时，可以提取正文中的链接、嵌套列表和代码块。CSV 转成表格后，编号开头的零和引号内的换行也能保留。你可以单独转换一份文件，也可以批量处理整个目录。输出沿用原来的子目录结构，在完整文件名后追加 `.md`。整理项目资料或给大模型准备上下文时，可以根据 Markdown 源码中的注释回查原文件，找到对应的段落、工作表区域或幻灯片。比如，核对一份销售汇总时，看到工作表名和 `B2:D5`，就知道该去原表的哪几行、哪几列查数。

## Install

From a checkout, install in one line:

```sh
cargo install --path . --locked
```

Prebuilt release archives contain exactly one executable. Download the archive for your platform from the repository's GitHub Releases page, extract it, and run `markflash` (or `markflash.exe`). The release targets are:

- Linux: `markflash-<version>-x86_64-unknown-linux-gnu.tar.gz`
- macOS: `markflash-<version>-aarch64-apple-darwin.tar.gz` — Apple Silicon
- Windows: `markflash-<version>-x86_64-pc-windows-msvc.zip`

Every release also publishes a combined `SHA256SUMS` file covering all archives; verify the downloaded archive against it before extracting.

```sh
markflash --version
```

## Quick start

Single file to stdout (Markdown on stdout, diagnostics and summary on stderr):

```sh
markflash tests/fixtures/brief.docx
```

Single file to a chosen Markdown file:

```sh
markflash tests/fixtures/brief.docx -o out/brief.docx.md
```

Recursive directory conversion:

```sh
markflash inbox -o out -j 4
```

The directory mode writes `out/<relative-parent>/<full-original-filename>.md`; for example, `inbox/a/plan.docx` becomes `out/a/plan.docx.md`. Diagnostics and the summary always go to stderr.

Source locator comments are useful for tracing output back to the original file, but they add length. Drop them when you only need clean Markdown:

```sh
markflash report.docx --no-source
```

Speaker notes are exported by default from PPTX files. Check them before sharing, or skip them entirely:

```sh
markflash talk.pptx --no-notes
```

## CLI reference

These are all public arguments:

| Argument | Values and defaults | Behavior |
| --- | --- | --- |
| `<INPUT>` | Required; one local regular file or directory | Dispatches by the final extension, ASCII case-insensitively. Accepts `.docx`, `.xlsx`, `.pptx`, `.html`, `.htm`, and `.csv`. No stdin, URLs, or multiple positional arguments. |
| `-o, --output <PATH>` | Single file: stdout when omitted. Directory mode: required. | For a single file, names the complete output file and must end in `.md`. In directory mode, names the output root. Missing parent directories are created. |
| `-j, --jobs <N>` | Integer 1–32; default is the smaller of available logical cores and 8; 1 if detection fails | Parallelizes files. Accepted for a single file but uses one worker. |
| `--no-source` | Off by default | Removes all source comments and Excel helper coordinates. Sheet names, slide page headings, and the speaker-notes title remain. |
| `--no-notes` | Speaker notes are included by default | Skips PPTX notes parts, their headings, and their locators. Other formats are unaffected. |
| `--delimiter <KIND>` | `comma` (default), `semicolon`, `tab`, `pipe` | Selects one delimiter for every CSV in the invocation. The parser never guesses. |
| `-h, --help` | No value | Prints usage, defaults, exit codes, and single-file/batch examples to stdout, then exits 0 without a summary. |
| `-V, --version` | No value | Prints `markflash <Cargo package version>` to stdout, then exits 0 without a summary. |
| `--` | — | Ends option parsing. |

Unknown options, repeated options, missing values, invalid values, and directory mode without `-o` are invocation errors. Help and version can be invoked independently.

### Directory behavior

- Directory input is recursive and includes hidden regular files. Symbolic links are not followed, devices and other special files are not read, and each link or special item counts as one `SKIP SPECIAL`. An unreadable subdirectory counts as one `FAIL IO`, and traversal continues with siblings.
- The input root must exist and be accessible and must not itself be a link. The input root and output root must be disjoint: neither may contain the other and they may not be equal. Existing paths are resolved at their real locations; not-yet-created parts are compared after normalizing against the nearest existing ancestor. Overlap, a wrong output-root type, or failure to create the root terminates with exit code 2 before traversal.
- Targets are enumerated before dispatch and checked in ascending relative-path UTF-8 byte order. A group whose target relative paths become identical after ASCII lowercasing is failed together as `FAIL COLLISION`; there is no winner. Non-UTF-8 paths count as `FAIL PATH`.
- Existing targets, including links, are never overwritten and count as `SKIP EXISTS`. Writes through directory links that would escape the output tree are rejected.
- Each file is converted completely before writing. Output goes to a temporary file in the target directory, is flushed, and is then published without overwriting. Failed writes clean up their temporary files. Stdout mode also completes conversion before emitting output.
- An empty directory produces an all-zero summary and exit code 0 while creating the output root.

## Output contract

- Output is UTF-8 without BOM and uses LF. A non-empty result ends with exactly one LF. Adjacent blocks are separated by one blank line; lists and tables do not contain inserted blank lines. Empty paragraphs are ignored.
- If there are no output blocks, the result is a zero-byte success with `WARN EMPTY`. An empty worksheet or slide still has a heading and is therefore not empty output.
- Source text is HTML-escaped for `&`, `<`, and `>`, and Markdown-significant characters are backslash-escaped. Line-start constructs such as `#`, `-`, `+`, or digits followed by `.` or `)` are escaped. Explicit line breaks become literal `<br>`. Code uses its own rules.
- Bold, italic, and bold-plus-italic use `**`, `*`, and `***`, with surrounding whitespace outside the markers. Adjacent identical styles are merged.
- Unordered list items use `- `; all ordered items use `1. ` and rely on the renderer for numbering. Nesting uses four ASCII spaces per level.
- Tables use GFM pipe syntax. Rows are padded to the widest row, the first row is the header, and a separator row is always emitted. Cell newlines or multiple paragraphs become `<br>`, literal pipes become `\|`, and block syntax is not embedded in cells.
- HTTP, HTTPS, mailto, fragment, and relative links are supported. Targets are trimmed and spaces, parentheses, angle brackets, and pipes are UTF-8 percent-encoded. Empty targets or unsupported protocols keep only the display text. A non-empty target with no label uses the target as the label.
- Fixed headings are generated in English, while source text remains in its original language.

## Source location markers

By default, each location unit is preceded by a standalone HTML comment with no blank line before its content. Comments are not placed between table rows or list items.

| Unit | Marker example |
| --- | --- |
| DOCX paragraph | `<!-- mf file=docs/a.docx p=3 -->` |
| DOCX list item range | `<!-- mf file=docs/a.docx p=4:6 -->` |
| DOCX table | `<!-- mf file=docs/a.docx table=2 -->` |
| XLSX sheet/range | `<!-- mf file=sales.xlsx sheet=Q%201 range=B2:D5 -->` |
| XLSX empty sheet | `<!-- mf file=sales.xlsx sheet=Archive range=empty -->` |
| PPTX slide | `<!-- mf file=talk.pptx slide=2 -->` |
| PPTX notes | `<!-- mf file=talk.pptx slide=2 part=notes -->` |
| HTML root block | `<!-- mf file=guide.html root=main block=3 -->` |
| CSV records | `<!-- mf file=data.csv records=1:4 -->` |

- In single-file mode, `file` is only the filename. In directory mode it is the relative path from the input root, with `/` separators.
- For paths and sheet names, only ASCII letters, digits, `.`, `_`, and `/` are kept literally. Every other UTF-8 byte—including spaces and hyphens—is percent-encoded as uppercase `%HH`.
- DOCX paragraph numbers count direct body paragraphs, including empty and image-only paragraphs, but not paragraphs in tables. List ranges use the first and last item paragraph numbers; a single item is written as one number. Tables are counted separately.
- XLSX ranges are original A1 rectangles. A single cell is written as `B2:B2`; an empty sheet uses `range=empty`.
- PPTX comments precede the slide heading and, separately, the notes heading. The slide page heading itself is `## Slide N`, and notes use `### Speaker notes`.
- HTML `root` is `main`, `article`, or `body`. Block numbers count non-empty top-level output blocks after cleanup. A whole list, code block, or table is one block; transparent containers do not count.
- CSV record numbers start at 1 and include the header. Empty physical lines are skipped, while a quoted field containing newlines remains part of one record. A single record is written as `1:1`.
- `--no-source` removes all these comments and Excel helper coordinates. It keeps worksheet names, slide page numbers, and the speaker-notes title.

## Supported formats

### DOCX

- Reads `word/document.xml` and emits direct children of `w:body` in document order: paragraphs and tables interleaved.
- Paragraph text concatenates run text without adding spaces. `w:tab` becomes one space; `w:br` and `w:cr` become explicit line breaks.
- Headings take priority over lists, which take priority over normal paragraphs. Direct `outlineLvl` is checked first, then the direct outline level of the referenced paragraph style. Levels 0–8 map to H1–H9 and are capped at H6; level 9 is body text. If no outline level exists, style IDs or names matching `Heading1`–`Heading9` or `标题 1`–`标题 9` are used, ignoring spaces and ASCII case. Font size is never used to guess headings.
- Lists read direct paragraph `numPr`, falling back to the paragraph style's `numPr`; `numId=0` cancels list formatting. Numbering definitions are resolved through `numbering.xml`. `bullet` produces unordered items, `none` returns to body text, and other defined numbering formats produce ordered items. Nesting starts at level 0 and may deepen by at most one level per item. Non-list paragraphs, empty paragraphs, tables, or a `numId` change end the current list block.
- Direct run `w:b` and `w:i` enable bold and italic; values `0`, `false`, and `off` disable them. `w:hyperlink` resolves `r:id` through document relationships; without an ID, `w:anchor` becomes a fragment link. The link wraps all runs in the hyperlink.
- Tables follow `tr`/`tc` order, preserving emphasis and links in cells. `gridSpan=N` adds `N-1` empty cells after the first; vertical-merge continuation cells stay empty. Nested tables are not expanded.
- All images are ignored, including inline, floating, VML, and alt text. Drawing subtrees are skipped without placeholders, files, or links; surrounding text is retained.
- `STYLE` warns when referenced styles cannot be parsed and processing continues with direct properties and style IDs. Missing numbering definitions fall back to unordered items with `NUMBERING`. Broken hyperlink relationships retain the text with `LINK`.
- Invalid, non-ZIP, encrypted, main-part-missing, XML-broken, or body-missing documents fail as `INVALID_OOXML`.

### XLSX

- Sheets follow `xl/workbook.xml` order and are resolved through workbook relationships. Each ordinary worksheet becomes a section headed `## Sheet: <original name>`, including hidden and veryHidden sheets and hidden rows and columns. Chart sheets are ignored. An empty sheet emits only its locator and heading.
- Cells use their references, with missing row or column values inferred from the preceding row or cell, starting at A1. Shared strings use zero-based `sharedStrings` indexes; `inlineStr` reads inline text, and rich text concatenates text runs while ignoring phonetic annotations. Booleans become `TRUE` or `FALSE`. Numbers, errors, ordinary strings, and ISO dates preserve the XML-decoded value. Numeric dates remain serial numbers; number formats are not applied.
- Formula cells emit only the cached `v` value under the same type rules. Formulas are not recalculated or printed. A missing or empty cache leaves the cell blank and emits `WARN NO_CACHE`; cached `0` is valid. Cached values may be stale.
- Invalid or missing shared strings leave the affected cell blank in place and emit `SHARED_STRING`; they are still regarded as content for bounding purposes.
- `mergeCell` keeps only the top-left cell and forces other covered cells empty. A merge whose top-left cell has content or a formula contributes the whole merge rectangle to the bounds.
- The data rectangle is the minimal bounding rectangle around non-empty values, formulas, unparseable shared-string cells, and the merges described above. Outer empty rows and columns and pure style cells are removed, while all internal empty rows and columns are retained. Empty strings are empty; `0` and `FALSE` are content.
- By default, a `Row` column and original Excel column-letter headers are added; each data row starts with its actual row number, using `AA`, `AB`, and so on past Z. With `--no-source`, both helper coordinates disappear and the rectangle's first row becomes the normal table header. First-row data is preserved in both modes.
- The example below shows the default coordinates:
  ```markdown
  <!-- mf file=sales.xlsx sheet=Q%201 range=B2:D5 -->
  ## Sheet: Q 1

  | Row | B | C | D |
  | --- | --- | --- | --- |
  | 2 | Item |  | Qty |
  | 3 | Tea |  | 2 |
  | 4 |  |  |  |
  | 5 | Total |  | 2 |
  ```
- Broken packages or workbooks, broken worksheet relationships, any broken worksheet XML, out-of-bounds coordinates, or invalid merges fail the whole file as `INVALID_OOXML`; a partial workbook is never delivered.

### PPTX

- Slides follow the relationship order in `ppt/presentation.xml` `p:sldIdLst`, not ZIP names or slide IDs. Hidden slides are included. Every page starts with `## Slide N`; pages are separated by a standalone `---` block, with no separator before or after the presentation. Empty slides still retain their page heading.
- Shapes are traversed in XML order inside `p:spTree`; grouped shapes are expanded depth-first in place. Text boxes and placeholders emit each non-empty `a:p` as a paragraph, concatenating runs and fields via `a:t`, with `a:br` as a line break. The first non-empty paragraph of a title or centered-title placeholder is H3; other paragraphs are normal. Footer, date, and automatic slide-number placeholders are excluded. Shapes are never reordered by screen coordinates.
- `graphicFrame` tables emit the shared table format in place, in row/cell order, using text only. Cells with true `hMerge` or `vMerge` remain empty continuation positions; spans are not expanded.
- By default, notes are located through the current slide's notesSlide relationship. Only `ph type="body"` text is read, using the normal text-box paragraph rules. Master, thumbnail, date, and page-number elements are ignored. Non-empty notes appear at the end of the slide after `### Speaker notes`; no relationship or empty notes produces no block. `--no-notes` skips notes parts entirely.
- A broken or missing notes target keeps the slide and emits `NOTES`. Broken packages, presentations, any body slide, or a missing body-slide relationship fail as `INVALID_OOXML`, without renumbering slides.

### HTML

- Uses an HTML5 fault-tolerant DOM. The following subtrees are skipped completely: `head`, `nav`, `header`, `footer`, `aside`, `script`, `style`, `noscript`, `template`, `form`, `iframe`, `svg`, `canvas`, and elements with `hidden`, `aria-hidden="true"`, or `role="navigation"`.
- The first `main`, then first `article`, then `body` that produces any non-empty block is selected. Only that root is emitted, once.
- DOM traversal keeps containers transparent and closes inline text paragraphs at block boundaries. Adjacent bare text and inline elements form a paragraph. Entities are decoded once. HTML whitespace collapses to one space outside code, and `br` creates an explicit line break.
- `h1`–`h6`, `p`, `strong`/`b`, `em`/`i`, and `a[href]` use the common heading, paragraph, emphasis, and link rules. `ul`/`ol` recurse through direct `li` children without duplicating child lists in the parent item; `start` and `value` are ignored. Multiple paragraphs in an `li` are joined with `<br>`. Ordinary tables use `tr` and direct `th`/`td` plain text, ignoring row/column spans and nested tables.
- `pre` becomes a standalone fenced code block; nested `code` does not produce inline markup. Decoded text, indentation, and internal newlines are preserved, with a final LF added if absent. The fence has at least three backticks and at least one more than the longest internal backtick run. A direct child `code` whose first `language-X` class has `X` restricted to ASCII letters, digits, `_`, `+`, and `-` appends `X` to the opening fence. Inline code uses the same algorithm with a minimum of one backtick and pads both ends with a space when the content begins or ends with a backtick.
- Comments and images are ignored. Scripts are not executed and CSS is neither fetched nor interpreted. No usable DOM fails as `INVALID_HTML`. No visible content produces empty output with `WARN EMPTY`; raw HTML source is never returned as fallback.

### CSV

- Uses the selected single-byte delimiter: comma, semicolon, tab, or pipe. CRLF, LF, and CR input are accepted. Zero-length physical lines outside quoted fields are ignored.
- The first logical record is always the header. Duplicate headers, empty headers, and trailing empty fields are retained. The widest record determines the column count; shorter records are padded on the right with empty cells and produce `WARN RAGGED`.
- A double quote opens a quoted field only at the start of a field. Quoted fields may contain delimiters and newlines; doubled double quotes represent one quote. Backslash has no escape meaning. Unterminated quotes, bare quotes inside unquoted fields, and a closing quote followed by anything other than a delimiter or line ending are format errors.
- Every field is text. Leading and trailing spaces are preserved, and values such as `001` remain unchanged. Numbers, dates, and formulas are not recognized. Field newlines become `<br>`; literal pipes are escaped as `\|`.
- Header-only input is emitted. An input with no logical records is empty and produces `WARN EMPTY`. Any quote-state or record-parsing failure fails the entire file as `INVALID_CSV`; a prefix of the file is never delivered.

## Hidden content, notes, and cached values

- XLSX includes hidden and veryHidden worksheets and hidden rows and columns. This is intentional so hidden spreadsheet content is not silently lost.
- PPTX includes hidden slides. Speaker notes are included by default, including their source locator, `### Speaker notes` heading, and body. `--no-notes` removes all three while preserving slide numbering.
- HTML `hidden`, `aria-hidden="true"`, and specified non-content elements are excluded as described above. DOCX images and their alt text are always ignored.
- XLSX formula values are saved caches only. They may be stale, and `markflash` never recalculates or evaluates formulas. Missing or empty cached values produce `NO_CACHE`; cached `0` is valid.

## Encoding and capacity limits

- HTML, CSV, and Office XML accept strict UTF-8 without BOM, or UTF-8, UTF-16LE, or UTF-16BE with a BOM. The BOM is removed before strict decoding. Data without a BOM is always treated as UTF-8; system code pages, HTML `meta`, and character-set guesswork are never used.
- Invalid byte sequences, unpaired UTF-16 surrogates, and decoded NUL characters fail required text as `ENCODING`. Input line endings are normalized to LF before processing. ZIP containers are read as binary.
- Hard limits:
  - Single input file: 64 MiB
  - One decompressed XML part read by the parser: 16 MiB
  - Cumulative actually-read package parts: 64 MiB
  - One padded worksheet: 1,000,000 raw cells
  - Final Markdown for one file: 64 MiB
  - Recursive traversal depth: 128
- Read and decompression sizes are counted as they happen. Rectangle growth is checked before multiplication; output length is checked incrementally. Exceeding any limit or overflowing size arithmetic fails the entire file as `LIMIT`, with no truncated delivery. Limits are never downgraded to optional-part warnings.

## Diagnostics and exit codes

Every processing unit is classified as exactly one of `ok`, `skipped`, or `failed`. A successful but degraded file is counted in `ok` and also increments `warned` once; distinct warning codes in one file are deduplicated. Warning-free successes are not printed per file.

Diagnostic lines have the form:

```text
LEVEL REASON_CODE PATH
```

`LEVEL` is `WARN`, `SKIP`, or `FAIL`. Paths use the same percent-encoding rule as source locators. In directory mode, diagnostics are emitted at the end, sorted by source relative-path bytes and then reason code, followed by the summary. Single-file mode also prints a summary.

```text
FAIL INVALID_OOXML bad.docx
SKIP UNSUPPORTED scan.pdf
summary total=7 ok=5 warned=0 skipped=1 failed=1
```

`total = ok + skipped + failed`. The exit codes are:

| Exit code | Meaning |
| --- | --- |
| 0 | All units succeeded; warnings are allowed. An empty directory produces an all-zero summary. Help and version return 0 and print no summary. |
| 1 | At least one unit was skipped or failed. Processing continues for other units. Warnings alone do not cause exit code 1. |
| 2 | Invocation error, invalid input root, invalid output root, or thread-pool initialization failure. A reason is written to stderr, no summary is printed, and conversion does not start. |

Reason codes:

- `WARN`: `EMPTY`, `STYLE`, `NUMBERING`, `LINK`, `NO_CACHE`, `SHARED_STRING`, `NOTES`, `RAGGED`
- `SKIP`: `UNSUPPORTED`, `SPECIAL`, `EXISTS`
- `FAIL`: `COLLISION`, `PATH`, `IO`, `INVALID_OOXML`, `INVALID_HTML`, `INVALID_CSV`, `ENCODING`, `LIMIT`, `INTERNAL`

Extension determines the parser; a failure never retries another format. A failed file reports only one failure reason and discards any accumulated warnings or partial content. Unexpected panics in worker tasks are isolated as `FAIL INTERNAL`; other tasks continue.

## Build and test

The repository contains `Cargo.lock` and uses stable Rust:

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

The GitHub Actions release workflow triggers on `v*` tags, pushes to `release/**` branches, or manual dispatch. It builds `x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, and `x86_64-pc-windows-msvc` release binaries, packages one executable per archive, creates a combined `SHA256SUMS`, and publishes all assets only after every build succeeds.

## Performance status

No verified benchmark figures are checked into this source delivery, so no latency, throughput, or MarkItDown speedup numbers are claimed. The fixed Linux x86_64 reference environment and official MarkItDown comparison required by the acceptance procedure were not available for measurement during this documentation pass.

For clarity, the acceptance pass lines—not measured results—are a median of at most 30 ms and a P95 of at most 75 ms per small Office format for cold single-file runs, and a four-thread median of at most 2.0 seconds for 100 files (at least 50 files/second). The four-thread and single-thread outputs must be byte-identical. Any future figures must come from the specified fixed reference machine and timing method.

## Out of scope

PDF, OCR, image or media conversion, URL fetching, network services, GUI operation, directory watching, stdin, plugins, legacy binary Office, macro-enabled formats, decryption, Strict OOXML, macro execution, embedded-object or attachment extraction, SmartArt/chart rendering, OLE, WordArt, theme/font/color reproduction, page layout, Word headers/footers, footnotes, endnotes, comments, text boxes, revision history, nested Word tables, Excel recalculation, external data refresh, pivot operations, conditional formatting, chart sheets, PowerPoint master backgrounds, animations, transitions, visual-reading-order inference, non-body notes-page elements, CSS rendering, and JavaScript execution are intentionally excluded from v1.
