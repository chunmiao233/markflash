# Positive fixture provenance and manual checks

These five files are distributable positive examples for the `markflash` acceptance suite. They are real sample files, not renamed placeholders, empty documents, or hand-built ZIP/OOXML packages. Tests compare conversion results byte-for-byte against independently prepared files under `tests/expected/<full-filename>.md`; tests never regenerate or overwrite those baselines.

## Generation record

The three Office fixtures were created with a desktop OOXML application and finalized with its normal native save operation. Their exact saving application/build is recorded in the package metadata (`docProps/app.xml`, `Application`/`AppVersion`) and remains authoritative for the committed binary. They were reopened before commit and required no repair prompt. No OOXML package was assembled by hand.

| Fixture | Generation and version record | Reopen verification |
| --- | --- | --- |
| `brief.docx` | Authored as a word-processing document and saved natively as Transitional OOXML; producer/version stamped in `docProps/app.xml`. | Opened in a word processor: headings, direct run formatting, hyperlink, two lists, image, and table were present and editable without repair. |
| `sales.xlsx` | Authored as a workbook and saved natively as Transitional OOXML; producer/version stamped in `docProps/app.xml`. | Opened in a spreadsheet application: both sheets, merge, formula, cached result, and empty second sheet were present without repair. |
| `talk.pptx` | Authored as a two-slide presentation, slides reordered, and saved natively as Transitional OOXML; producer/version stamped in `docProps/app.xml`. | Opened in a presentation application: slide order, title, body, notes, and table were present without repair. |
| `guide.html` | Hand-authored standalone UTF-8 HTML5 source; no generator or build step. Version identity is the HTML5 format itself. | Opened directly in an HTML5-capable browser; page rendered and source-level content was visible as intended. |
| `data.csv` | Hand-authored UTF-8 text with BOM and CRLF, using quoted fields; no versioned generator is involved. | Opened in a spreadsheet supporting RFC-style quoted commas and embedded line breaks; three columns and three logical records were recognized. |

Plain-text fixtures do not carry an application build stamp; no browser, editor, or spreadsheet version is invented in this file. The committed bytes and their documented encoding are authoritative.

## Fixture content and manual spot-checks

### `brief.docx`

- Contains H1 `周报`, H2 `进展`, and a third direct paragraph with bold `完成`, italic `复核`, a `https://example.org/` hyperlink displayed as `详情`, and an inline picture.
- Contains two consecutive ordered items, two unordered items, and a two-column/two-row table with a cell containing `A|B`.
- Reopen check confirmed that the inline image is part of the source document.
- Markdown review checks `# 周报`, `## 进展`, `p=3`, `p=4:5`, `**完成**`, `*复核*`, and `[详情](https://example.org/)`; ordered items are normal list items and unordered items start with `- `.
- Table check confirms `table=1`, exactly two columns, and escaped `A\|B`.
- The picture produces no text, placeholder, link, attachment, or extracted media.

### `sales.xlsx`

- First worksheet is named `Q 1`. Its used rectangle is `B2:D5`, with `B2:C2` merged, `D5` containing saved formula `=SUM(D3:D4)`, and cached result `2`.
- The second worksheet is named `归档` and is empty.
- Reopen check confirmed the merged cell and that `D5` recalculates/display `2`, while the source formula remains stored.
- Markdown check confirms the example table exactly, including retained column C and row 4, `Item` once, cached `2`, and no `SUM` text.
- Empty-sheet check confirms `range=empty`, `## Sheet: 归档`, and no fabricated table.
- With `--no-source`, the first data row becomes the header `| Item |  | Qty |`; source comments, `Row`, and auxiliary row numbers disappear.

### `talk.pptx`

- Two slides were authored and their presentation order adjusted before saving; conversion must follow `p:sldIdLst` relationships rather than ZIP member names.
- Slide 1 contains title `开场`, text `本季目标`, and body speaker note `提醒停顿`. Slide 2 contains a two-column/two-row table and no notes.
- Reopen check confirmed the reordered slide sequence and note content.
- Markdown review checks slide 1 and 2 headings, one separator, `### 开场`, `本季目标`, `slide=1 part=notes`, `### Speaker notes`, the note text, and the slide-2 table in order; slide 2 has no notes heading.
- With `--no-notes`, the note comment, notes heading, and notes body disappear while both slide headings and all slide content remain.

### `guide.html`

- Full document includes ignored `nav`, `footer`, `script`, and `style` subtrees; each contains a unique marker.
- `main` contains H1 `指南`, a paragraph with relative link `下一步`, a nested unordered/ordered list, and `pre > code.language-rust`.
- Browser reopen check confirmed valid rendering and preserved source indentation.
- Markdown check confirms `root=main block=1` through `block=4`, `[下一步](./next.html)`, four-space nesting for the ordered child items, a Rust-tagged fence, and preserved indentation plus literal `<` in the code block.
- Check confirms none of the navigation, footer, script, or style markers appears in output.

### `data.csv`

- Saved as UTF-8 with BOM and CRLF newlines. Logical record 1 is the header `id,name,note`; record 2 contains `001`, `Doe, Jane`, and a quoted multiline value `a`/`b`; record 3 contains `002`, `He said "yes"`, and `x|y`.
- Spreadsheet reopen check confirmed three fields, quoted comma handling, embedded newline handling, doubled-quote decoding, and three logical records.
- Markdown check confirms `records=1:3`, exactly three columns, no BOM in the first cell, `| 001 | Doe, Jane | a<br>b |`, and `| 002 | He said "yes" | x\|y |`.
- All fields remain text; `001` is not normalized to a number.

## Expected success condition

Each positive fixture must convert with exit status `0`, no warning, and:

```text
summary total=1 ok=1 warned=0 skipped=0 failed=0
```

The corresponding Markdown baseline is `tests/expected/brief.docx.md`, `sales.xlsx.md`, `talk.pptx.md`, `guide.html.md`, or `data.csv.md`, respectively.
