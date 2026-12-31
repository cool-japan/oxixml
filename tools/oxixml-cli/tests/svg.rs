//! Integration tests for `oxixml svg`.

mod support;

use support::{TempFile, run, run_no_stdin};

const CLEAN_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"
       viewBox="0 0 100 50">
  <rect id="r1" width="10" height="10"/>
  <circle id="c1" cx="50" cy="25" r="20"/>
  <path id="p1" d="M0 0 L10 10 L20 0 Z"/>
</svg>"##;

/// Valid SVG with the constructs that 0.2.0 reported by mistake: inherited
/// paint and text attributes on the containers, lists of positions on `text`
/// and `tspan`, `to` on `set`, and `pathLength` on the basic shapes.
const INHERITANCE_AND_LISTS_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg"
       viewBox="0 0 800 500" width="800" height="500" font-family="sans-serif" font-size="14">
  <g fill="none" stroke="#94a3b8" stroke-width="2" stroke-linecap="round"
     stroke-linejoin="round" stroke-miterlimit="4" stroke-dasharray="6 3"
     stroke-dashoffset="1.5" stroke-opacity="0.9" fill-opacity="0.85" fill-rule="evenodd">
    <rect x="30" y="30" width="100" height="60" rx="8" ry="8" pathLength="320"/>
    <circle cx="170" cy="60" r="24" pathLength="150">
      <set attributeName="visibility" to="visible" begin="0.5s"/>
    </circle>
    <ellipse cx="235" cy="60" rx="22" ry="14" pathLength="100"/>
    <line x1="30" y1="115" x2="255" y2="115" pathLength="225"/>
    <polyline points="35,100 65,92 95,102" pathLength="60"/>
    <polygon points="150,95 170,88 185,104" pathLength="70"/>
    <path d="M30 175 h40 v20 H30 Z" pathLength="120"/>
  </g>
  <g font-weight="700" font-style="normal" text-anchor="start" dominant-baseline="alphabetic"
     letter-spacing="0.5px" word-spacing="2px" fill="#f8fafc">
    <text x="320 332 344" y="42" dx="0 1 2" dy="0">SVG
      <tspan x="400, 410" y="50" dx="6" dy="0,1">1.1 / 2</tspan>
    </text>
  </g>
</svg>"##;

const DUPLICATE_ID_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg">
  <rect id="dup" width="1" height="1"/>
  <circle id="dup" r="1"/>
</svg>"##;

#[test]
fn help_is_rendered() {
    let (status, stdout, stderr) = run_no_stdin(&["svg", "--help"]);
    assert_eq!(status, 0);
    assert!(stdout.contains("oxixml svg"));
    assert!(stdout.contains("USAGE:"));
    assert!(stderr.is_empty());
}

#[test]
fn lint_clean_file_exits_zero() {
    let input = TempFile::new("svg-clean", "svg", CLEAN_SVG);
    let (status, stdout, stderr) = run_no_stdin(&["svg", input.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(
        stdout.contains("0 error(s), 0 warning(s), 0 info(s)"),
        "{stdout}"
    );
}

#[test]
fn lint_reports_nothing_on_inherited_attributes_position_lists_set_and_path_length() {
    let input = TempFile::new("svg-inherited", "svg", INHERITANCE_AND_LISTS_SVG);
    let (status, stdout, stderr) = run_no_stdin(&["svg", input.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(
        stdout.contains("0 error(s), 0 warning(s), 0 info(s)"),
        "{stdout}"
    );
}

#[test]
fn a_duplicate_id_exits_validation_failure_and_prints_the_code() {
    let input = TempFile::new("svg-dup-id", "svg", DUPLICATE_ID_SVG);
    let (status, stdout, stderr) = run_no_stdin(&["svg", input.path()]);
    assert_eq!(status, 3, "{stderr}");
    assert!(stdout.contains("error:"), "{stdout}");
    assert!(stdout.contains("[duplicate-id]"), "{stdout}");
    assert!(stdout.contains("1 error(s)"), "{stdout}");
}

#[test]
fn stats_output_has_the_expected_shape() {
    let input = TempFile::new("svg-stats", "svg", CLEAN_SVG);
    let (status, stdout, stderr) = run_no_stdin(&["svg", "--stats", input.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("width: 100"), "{stdout}");
    assert!(stdout.contains("height: 50"), "{stdout}");
    assert!(stdout.contains("viewBox: 0 0 100 50"), "{stdout}");
    assert!(stdout.contains("elements: 4 total"), "{stdout}");
    assert!(stdout.contains("  svg: 1"), "{stdout}");
    assert!(stdout.contains("  rect: 1"), "{stdout}");
    assert!(stdout.contains("  circle: 1"), "{stdout}");
    assert!(stdout.contains("  path: 1"), "{stdout}");
    assert!(stdout.contains("ids: 3"), "{stdout}");
    assert!(stdout.contains("url() references: 0"), "{stdout}");
    assert!(stdout.contains("paths: 1"), "{stdout}");
    assert!(stdout.contains("path segments: 4"), "{stdout}");
}

#[test]
fn pretty_output_round_trips_through_a_parse() {
    let input = TempFile::new("svg-pretty", "svg", CLEAN_SVG);
    let (status, stdout, stderr) = run_no_stdin(&["svg", "--pretty", input.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("<rect"));
    assert!(stdout.contains('\n'), "pretty output should be indented");

    // Doing it again changes nothing.
    let (again, stdout_again, stderr_again) = run(&["svg", "--pretty", "-"], stdout.as_bytes());
    assert_eq!(again, 0, "{stderr_again}");
    assert_eq!(stdout_again, stdout);

    // Feeding the pretty-printed output back through `svg` (default lint mode) proves it
    // re-parses as a well-formed, still-`svg`-rooted document and stays lint-clean — a
    // structural round trip.
    let (status2, stdout2, stderr2) = run(&["svg", "-"], stdout.as_bytes());
    assert_eq!(status2, 0, "{stderr2}");
    assert!(
        stdout2.contains("0 error(s), 0 warning(s), 0 info(s)"),
        "{stdout2}"
    );
}

#[test]
fn min_output_is_more_compact_than_pretty_output() {
    // Unlike `CLEAN_SVG`, which is laid out already, this fixture has no white space between
    // its elements at all, so `--pretty` must *insert* the indentation that `--min` omits.
    let single_line = r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="1" height="1"/><circle r="1"/></svg>"##;
    let input = TempFile::new("svg-min", "svg", single_line);
    let (pretty_status, pretty_stdout, _) = run_no_stdin(&["svg", "--pretty", input.path()]);
    let (min_status, min_stdout, min_stderr) = run_no_stdin(&["svg", "--min", input.path()]);
    assert_eq!(pretty_status, 0);
    assert_eq!(min_status, 0, "{min_stderr}");
    assert!(
        min_stdout.len() < pretty_stdout.len(),
        "pretty={pretty_stdout:?} min={min_stdout:?}"
    );
    assert!(min_stdout.contains("<rect"));
}

#[test]
fn pretty_takes_precedence_over_stats_and_min() {
    let input = TempFile::new("svg-precedence", "svg", CLEAN_SVG);
    let (status, stdout, stderr) =
        run_no_stdin(&["svg", "--stats", "--min", "--pretty", input.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(stdout.contains("<rect"));
    assert!(!stdout.contains("elements:"), "{stdout}");
}

#[test]
fn quiet_suppresses_info_findings_and_the_summary_line() {
    // `xlink:href` alongside a bare `href` is an info-severity deprecation note (`xlink:href`
    // family), not an error — a fixture that trips it but nothing more severe.
    let deprecated_only = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
  <linearGradient id="g"><stop offset="0" stop-color="red"/></linearGradient>
  <rect id="r1" width="1" height="1" fill="url(#g)"/>
  <use id="u1" href="#r1" xlink:href="#r1"/>
</svg>"##;
    let input = TempFile::new("svg-quiet", "svg", deprecated_only);
    let (status, stdout, stderr) = run_no_stdin(&["svg", "--quiet", input.path()]);
    assert_eq!(status, 0, "{stderr}");
    assert!(!stdout.contains("info:"), "{stdout}");
    assert!(!stdout.contains("error(s)"), "{stdout}");
}

/// A hook or a script needs to know of a warning by the exit code alone.
#[test]
fn deny_warnings_makes_a_warning_a_failure() {
    let document = |content: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\">{content}</svg>"
        )
    };
    for (content, plain, denied) in [
        ("<rect widht=\"10\" height=\"1\"/>", 0, 3),
        ("<rect width=\"ten\" height=\"1\"/>", 0, 3),
        // A finding of info severity: the attribute is deprecated, and valid.
        ("<rect id=\"a\"/><use xlink:href=\"#a\"/>", 0, 0),
        ("<rect width=\"10\" height=\"1\"/>", 0, 0),
        ("<rect id=\"a\"/><rect id=\"a\"/>", 3, 3),
    ] {
        let text = document(content);
        let (status, _, _) = run(&["svg", "-"], text.as_bytes());
        assert_eq!(status, plain, "{content}");
        let (status, stdout, stderr) = run(&["svg", "--deny-warnings", "-"], text.as_bytes());
        assert_eq!(
            (status, stderr.as_str()),
            (denied, ""),
            "{content}: {stdout}"
        );
        // The findings are printed as ever, with --quiet too.
        let (status, quiet, _) = run(&["svg", "--quiet", "--deny-warnings"], text.as_bytes());
        assert_eq!(status, denied, "{content}");
        assert_eq!(quiet.is_empty(), denied == 0, "{content}: {quiet}");
    }
}

#[test]
fn deny_warnings_with_a_mode_that_does_not_lint_is_a_usage_error() {
    for mode in ["--pretty", "--min", "--stats"] {
        let (status, stdout, stderr) = run(&["svg", "--deny-warnings", mode, "-"], b"<svg/>");
        assert_eq!((status, stdout.as_str()), (1, ""), "{mode}");
        assert!(stderr.contains(mode), "{stderr}");
    }
}

#[test]
fn missing_input_is_a_processing_error() {
    let (status, stdout, stderr) =
        run_no_stdin(&["svg", "/no/such/directory/oxixml-cli-svg-test.svg"]);
    assert_eq!(status, 2);
    assert!(stdout.is_empty());
    assert!(!stderr.is_empty());
}

#[test]
fn a_non_svg_document_is_a_processing_error_not_a_lint_finding() {
    let (status, stdout, stderr) = run(&["svg", "-"], b"<catalog/>");
    assert_eq!(status, 2);
    assert!(stdout.is_empty());
    assert!(!stderr.is_empty());
}

#[test]
fn stdin_input_is_read_when_the_path_is_a_dash() {
    let (status, stdout, stderr) = run(&["svg", "-"], CLEAN_SVG.as_bytes());
    assert_eq!(status, 0, "{stderr}");
    assert!(
        stdout.contains("0 error(s), 0 warning(s), 0 info(s)"),
        "{stdout}"
    );
}

#[test]
fn omitting_the_input_path_also_reads_from_stdin() {
    let (status, stdout, stderr) = run(&["svg"], CLEAN_SVG.as_bytes());
    assert_eq!(status, 0, "{stderr}");
    assert!(
        stdout.contains("0 error(s), 0 warning(s), 0 info(s)"),
        "{stdout}"
    );
}

#[test]
fn too_many_input_paths_is_a_usage_error() {
    let (status, _stdout, stderr) = run_no_stdin(&["svg", "a.svg", "b.svg"]);
    assert_eq!(status, 1);
    assert!(stderr.contains("at most one"));
}

#[test]
fn quiet_and_verbose_together_is_a_usage_error() {
    let (status, _stdout, stderr) =
        run(&["svg", "--quiet", "--verbose", "-"], CLEAN_SVG.as_bytes());
    assert_eq!(status, 1);
    assert!(stderr.contains("--quiet"));
    assert!(stderr.contains("--verbose"));
}
