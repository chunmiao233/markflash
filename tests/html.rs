mod common;

use common::{run_markflash_in, temp_workspace, CapturedRun};

const SUCCESS_STDERR: &str = "summary total=1 ok=1 warned=0 skipped=0 failed=0\n";

fn run_html(filename: &str, html: &str) -> CapturedRun {
    let workspace = temp_workspace();
    workspace.write_text(filename, html);
    run_markflash_in(workspace.path(), [filename])
}

fn assert_success_without_warnings(run: &CapturedRun) {
    run.assert_code(0);
    assert_eq!(run.stderr_utf8(), SUCCESS_STDERR);
}

#[test]
fn malformed_tags_are_repaired_by_html5_parser() {
    let input = r#"<!doctype html>
<html><body>
<main>
<p>Alpha
<p>Beta
<ul>
<li>One
<li>Two
</ul>
</main>
</body></html>"#;

    let run = run_html("unclosed.html", input);
    assert_success_without_warnings(&run);

    let expected = r#"<!-- mf file=unclosed.html root=main block=1 -->
Alpha

<!-- mf file=unclosed.html root=main block=2 -->
Beta

<!-- mf file=unclosed.html root=main block=3 -->
- One
- Two
"#;
    assert_eq!(run.stdout_utf8(), expected);
}

#[test]
fn article_is_selected_when_no_main_exists() {
    let input = r#"<!doctype html>
<html><body>
<nav>NAV_ONLY</nav>
<article>
  <h1>Article Title</h1>
  <p>Article body.</p>
</article>
<p>Outside body.</p>
</body></html>"#;

    let run = run_html("article.html", input);
    assert_success_without_warnings(&run);

    let expected = r#"<!-- mf file=article.html root=article block=1 -->
# Article Title

<!-- mf file=article.html root=article block=2 -->
Article body.
"#;
    let output = run.stdout_utf8();
    assert_eq!(output, expected);
    assert!(!output.contains("NAV_ONLY"));
    assert!(!output.contains("Outside body."));
}

#[test]
fn scripts_styles_and_excluded_landmarks_are_removed() {
    let input = r#"<!doctype html>
<html>
<head>
  <title>Ignored title</title>
  <style>.x { color: red; } /* HEAD_STYLE_MARKER */</style>
  <script>var x = "HEAD_SCRIPT_MARKER";</script>
</head>
<body>
  <nav>NAV_MARKER</nav>
  <header>HEADER_MARKER</header>
  <aside>ASIDE_MARKER</aside>
  <main>
    <p>Visible <strong>text</strong>.</p>
    <script>var y = "MAIN_SCRIPT_MARKER";</script>
    <style>.y { color: blue; } /* MAIN_STYLE_MARKER */</style>
  </main>
  <footer>FOOTER_MARKER</footer>
</body>
</html>"#;

    let run = run_html("clean.html", input);
    assert_success_without_warnings(&run);

    let expected = r#"<!-- mf file=clean.html root=main block=1 -->
Visible **text**.
"#;
    let output = run.stdout_utf8();
    assert_eq!(output, expected);
    for marker in [
        "HEAD_SCRIPT_MARKER",
        "HEAD_STYLE_MARKER",
        "MAIN_SCRIPT_MARKER",
        "MAIN_STYLE_MARKER",
        "NAV_MARKER",
        "HEADER_MARKER",
        "ASIDE_MARKER",
        "FOOTER_MARKER",
    ] {
        assert!(!output.contains(marker), "excluded marker leaked: {marker}");
    }
}

#[test]
fn all_excluded_content_produces_empty_warning() {
    let input = r#"<!doctype html>
<html>
<head>
  <script>ONLY_HEAD_SCRIPT</script>
  <style>ONLY_HEAD_STYLE</style>
</head>
<body>
  <nav>ONLY_NAV</nav>
  <script>ONLY_BODY_SCRIPT</script>
  <style>ONLY_BODY_STYLE</style>
</body>
</html>"#;

    let run = run_html("empty.html", input);
    run.assert_code(0);
    run.assert_stdout_empty();
    assert_eq!(
        run.stderr_utf8(),
        "WARN EMPTY empty.html\nsummary total=1 ok=1 warned=1 skipped=0 failed=0\n"
    );
}

#[test]
fn links_apply_scheme_and_target_encoding_rules() {
    let input = r##"<!doctype html>
<html><body>
<main>
<p>Read <a href="./next.html">next</a>, <a href="https://example.org/a b(c)|d">the <strong>guide</strong></a>, <a href="#part">part</a>, <a href="mailto:team@example.org">mail</a>, and <a href="javascript:alert(1)">bad</a>.</p>
</main>
</body></html>"##;

    let run = run_html("links.html", input);
    assert_success_without_warnings(&run);

    let expected = r#"<!-- mf file=links.html root=main block=1 -->
Read [next](./next.html), [the **guide**](https://example.org/a%20b%28c%29%7Cd), [part](#part), [mail](mailto:team@example.org), and bad.
"#;
    assert_eq!(run.stdout_utf8(), expected);
}

#[test]
fn pre_code_fences_follow_language_and_backtick_rules() {
    let input = r#"<!doctype html>
<html><body>
<main>
<pre><code class="language-rust">fn main() {
    if 1 &lt; 5 {
        println!("ok");
    }
}</code></pre>
<pre><code class="language-bad!">a
````
b</code></pre>
</main>
</body></html>"#;

    let run = run_html("fences.html", input);
    assert_success_without_warnings(&run);

    let expected = r#"<!-- mf file=fences.html root=main block=1 -->
```rust
fn main() {
    if 1 < 5 {
        println!("ok");
    }
}
```

<!-- mf file=fences.html root=main block=2 -->
`````
a
````
b
`````
"#;
    assert_eq!(run.stdout_utf8(), expected);
}

#[test]
fn inline_code_uses_dynamic_fences_and_padding() {
    let input = r#"<!doctype html>
<html><body>
<main>
<p>A <code>plain</code> B <code>`tick`</code> C <code>``two``</code>.</p>
</main>
</body></html>"#;

    let run = run_html("inline.html", input);
    assert_success_without_warnings(&run);

    let expected = r#"<!-- mf file=inline.html root=main block=1 -->
A `plain` B `` `tick` `` C ``` ``two`` ```.
"#;
    assert_eq!(run.stdout_utf8(), expected);
}
