#!/usr/bin/env bash
# oxixml-10way.sh: all ten subcommands of `oxixml` in one audit of one XML document
#
# Usage:
#   ./oxixml-10way.sh                                    # self-test on built-in fixtures
#   ./oxixml-10way.sh in.xml -s a.xsd -s b.xsd -s r.sch  # your document against several schemas
#   cat doc.xml | ./oxixml-10way.sh - -x -c catalog.xml -q query.rq
#
# The document is read once and sent through named pipes to seven branches that run at the same
# time. The report ends with a proof: the RDF made from the document has the same canonical hash
# (RDFC-1.0) whether it is hashed at once or after Turtle, JSON-LD, N-Triples and HDT.
#
# Needs bash 3.2 or later, awk, mkfifo, and sha256sum or shasum. OXI names the program to run if
# it is not the `oxixml` on the PATH: OXI=target/release/oxixml ./oxixml-10way.sh
#
# Exit status, as that of oxixml itself: 0 all is well, 1 a command line was invalid, 2 something
# could not be read or processed, 3 the document is not well-formed or not valid.
set -Eeuo pipefail
IFS=$'\n\t'

: "${OXI:=oxixml}"
: "${RUN_ID:=oxixml-10way}"

IN="" CATALOG="" BASE="" PHASE="" DTD_ROOT="" SPARQL_FILE=""
USE_XINCLUDE=0 VERBOSE_FLAG="--quiet"
XSD_LIST=() OTHER_SCHEMAS=()

usage() {
  cat <<'EOF'
Usage: oxixml-10way.sh [INPUT|-] [options]
  -s <FILE>   Schema (.xsd: repeatable, combined into one; .dtd/.rng/.rnc/.sch: run in parallel)
  -p <NAME>   Schematron --phase
  -d <DIR>    DTD --dtd-root
  -c <FILE>   OASIS XML --catalog
  -b <IRI>    --base IRI (default: the location of INPUT)
  -x          --xinclude (for fmt, validate, transform, query and canon)
  -q <FILE>   SPARQL query file (default: a query made from the results)
  -v          --verbose instead of --quiet
  -h          Print this help
Without INPUT, the self-test runs.
EOF
}

usage_error() {
  (( $# > 0 )) && printf '%s\n' "$1" >&2
  usage >&2
  exit 1
}

while (( $# > 0 )); do
  case "$1" in
    -s) [[ $# -ge 2 ]] || usage_error
        case "$2" in
          *.xsd|*.XSD) XSD_LIST+=("$2") ;;
          *.dtd|*.DTD) OTHER_SCHEMAS+=("dtd:$2") ;;
          *.rng|*.RNG) OTHER_SCHEMAS+=("rng:$2") ;;
          *.rnc|*.RNC) OTHER_SCHEMAS+=("rnc:$2") ;;
          *.sch|*.SCH) OTHER_SCHEMAS+=("schematron:$2") ;;
          *) usage_error "unknown schema extension: $2" ;;
        esac; shift 2 ;;
    -p) [[ $# -ge 2 ]] || usage_error; PHASE=$2; shift 2 ;;
    -d) [[ $# -ge 2 ]] || usage_error; DTD_ROOT=$2; shift 2 ;;
    -c) [[ $# -ge 2 ]] || usage_error; CATALOG=$2; shift 2 ;;
    -b) [[ $# -ge 2 ]] || usage_error; BASE=$2; shift 2 ;;
    -q) [[ $# -ge 2 ]] || usage_error; SPARQL_FILE=$2; shift 2 ;;
    -x) USE_XINCLUDE=1; shift ;;
    -v) VERBOSE_FLAG="--verbose"; shift ;;
    -h|--help) usage; exit 0 ;;
    -)  [[ -z $IN ]] || usage_error; IN="-"; shift ;;
    -*) usage_error "unknown option: $1" ;;
    *)  [[ -z $IN ]] || usage_error; IN=$1; shift ;;
  esac
done

if ! command -v "$OXI" >/dev/null 2>&1; then
  printf '%s: not found; install it with cargo install oxixml-cli, or set OXI to the program\n' "$OXI" >&2
  exit 2
fi

_sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum | awk '{print $1}'
  else
    shasum -a 256 | awk '{print $1}'
  fi
}

# The file: IRI of an absolute path: every byte that is not unreserved is percent-encoded
file_iri() {
  local LC_ALL=C path=$1 out="" c n i
  for (( i = 0; i < ${#path}; i++ )); do
    c=${path:i:1}
    case "$c" in
      [A-Za-z0-9/._~-]) out+=$c ;;
      *) printf -v n '%d' "'$c"; printf -v c '%%%02X' $(( n & 255 )); out+=$c ;;
    esac
  done
  printf 'file://%s' "$out"
}

# Exit status of oxixml -> bit of the status mask (anything unknown counts as "not processed")
map_rc() {
  case "${1:-0}" in
    0) echo 0 ;;
    1) echo 1 ;;
    2) echo 2 ;;
    3) echo 4 ;;
    *) echo 2 ;;
  esac
}

D=$(mktemp -d)
trap 'rc=$?; rm -rf -- "$D"; exit "$rc"' EXIT

# Eleven named pipes: seven branches, the second reader of the RDF, three readers of the SVG
mkfifo "$D"/{f_ind,f_pre,f_c14n11,f_exc,f_xpath,f_xq,f_xsl,f_rdfc_dir,f_svg_lint,f_svg_stats,f_svg_min}

# --- Built-in XSLT 1.0: any XML -> RDF/XML with a blank node ---
cat > "$D/to_rdf.xsl" <<'XSL'
<?xml version="1.0" encoding="UTF-8"?>
<xsl:stylesheet version="1.0"
  xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
  xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
  xmlns:ox="urn:oxixml:meta#">
  <xsl:output method="xml" encoding="UTF-8" indent="yes"/>
  <xsl:param name="run_id" select="'default'"/>
  <xsl:template match="/">
    <rdf:RDF>
      <rdf:Description rdf:about="urn:oxixml:doc:root">
        <ox:runId><xsl:value-of select="$run_id"/></ox:runId>
        <ox:rootName><xsl:value-of select="local-name(*)"/></ox:rootName>
        <ox:elemCount rdf:datatype="http://www.w3.org/2001/XMLSchema#integer"><xsl:value-of select="count(//*)"/></ox:elemCount>
        <ox:metrics>
          <rdf:Description>
            <ox:leafCount rdf:datatype="http://www.w3.org/2001/XMLSchema#integer"><xsl:value-of select="count(//*[not(*)])"/></ox:leafCount>
            <ox:attrCount rdf:datatype="http://www.w3.org/2001/XMLSchema#integer"><xsl:value-of select="count(//@*)"/></ox:attrCount>
          </rdf:Description>
        </ox:metrics>
      </rdf:Description>
    </rdf:RDF>
  </xsl:template>
</xsl:stylesheet>
XSL

# --- Built-in XQuery 3.1: any XML -> SPARQL Query Results XML Format ---
cat > "$D/to_srx.xq" <<'XQ'
<sparql xmlns="http://www.w3.org/2005/sparql-results#">
  <head>
    <variable name="elem"/>
    <variable name="depth"/>
    <variable name="attrs"/>
  </head>
  <results>{
    for $e in //*
    return
      <result>
        <binding name="elem"><literal>{local-name($e)}</literal></binding>
        <binding name="depth"><literal datatype="http://www.w3.org/2001/XMLSchema#integer">{count($e/ancestor::*)}</literal></binding>
        <binding name="attrs"><literal datatype="http://www.w3.org/2001/XMLSchema#integer">{count($e/@*)}</literal></binding>
      </result>
  }</results>
</sparql>
XQ

# --- Without INPUT: fixtures that use all ten subcommands and their main options ---
if [[ -z $IN ]]; then
  USE_XINCLUDE=1
  BASE=$(file_iri "$D/in.xml")
  PHASE="strict"
  CATALOG="$D/catalog.xml"

  # The only way from the URN in the xi:include below to the file
  cat > "$D/catalog.xml" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<catalog xmlns="urn:oasis:names:tc:entity:xmlns:xml:catalog">
  <uri name="urn:oxixml:demo:frag" uri="frag.xml"/>
</catalog>
XML

  # The included fragment declares the namespace of its future parent
  cat > "$D/frag.xml" <<'XML'
<item xmlns="urn:oxixml:demo" id="i2" weight="20">included-fragment</item>
XML

  # Declared as ISO-8859-1, with a comment, an indent of eight spaces and an XInclude
  cat > "$D/in.xml" <<'XML'
<?xml version="1.0" encoding="ISO-8859-1"?>
<!-- OxiXML ten-command audit fixture -->
<bundle xmlns="urn:oxixml:demo" id="b1">
        <item id="i1" weight="10">inline-entry</item>
        <xi:include xmlns:xi="http://www.w3.org/2001/XInclude" href="urn:oxixml:demo:frag"/>
</bundle>
XML

  # RELAX NG compact syntax: allows for the xml:base and xml:lang that XInclude adds
  cat > "$D/rule.rnc" <<'RNC'
default namespace = "urn:oxixml:demo"
start = element bundle {
  attribute id { text },
  element item {
    attribute id { text },
    attribute weight { xsd:integer },
    attribute xml:base { text }?,
    attribute xml:lang { text }?,
    text
  }+
}
RNC

  # Schematron: --phase strict checks the number of items and their sum after XInclude
  cat > "$D/rule.sch" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<schema xmlns="http://purl.oclc.org/dsdl/schematron" defaultPhase="strict">
  <ns prefix="d" uri="urn:oxixml:demo"/>
  <phase id="strict"><active pattern="integrity"/></phase>
  <pattern id="integrity">
    <rule context="d:bundle">
      <assert test="count(d:item) = 2">XInclude must yield 2 items</assert>
      <assert test="sum(d:item/@weight) = 30">Total weight must be 30</assert>
    </rule>
  </pattern>
</schema>
XML

  OTHER_SCHEMAS+=("rnc:$D/rule.rnc" "schematron:$D/rule.sch")
elif [[ $IN == "-" ]]; then
  cat > "$D/in.xml"
else
  cat -- "$IN" > "$D/in.xml"
  [[ -n $BASE ]] || BASE=$(file_iri "$(cd -- "$(dirname -- "$IN")" && pwd)/$(basename -- "$IN")")
fi

# Options, by what the subcommands accept
#   COMMON_OPTS: lint, svg, sparql, convert, canon --algorithm rdfc10
#   XML_OPTS:    fmt, validate, transform, query, canon (of XML)
COMMON_OPTS=("$VERBOSE_FLAG")
XML_OPTS=("$VERBOSE_FLAG")
if (( USE_XINCLUDE )); then XML_OPTS+=(--xinclude); fi
if [[ -n $CATALOG ]];  then XML_OPTS+=(--catalog "$CATALOG"); fi
if [[ -n $BASE ]];     then XML_OPTS+=(--base "$BASE"); fi

BM=0
rec_rc() { printf '%s=%d\n' "$1" "$2" > "$D/rc_$1"; }

# ==============================================================================
# Stage 1: [1/10] oxixml lint (well-formedness and namespaces; stops here if it fails)
# ==============================================================================
rc=0
"$OXI" lint "${COMMON_OPTS[@]}" "$D/in.xml" >"$D/lint.out" 2>"$D/lint.err" || rc=$?
rec_rc "lint" "$rc"
if (( rc != 0 )); then
  cat "$D/lint.out" "$D/lint.err" >&2
  exit "$rc"
fi

# ==============================================================================
# Stage 2: [2/10] oxixml validate (all XSDs as one schema, every other schema in parallel)
# ==============================================================================
P_VAL=()
VAL_IDX=0
if (( ${#XSD_LIST[@]} > 0 )); then
  VAL_IDX=$(( VAL_IDX + 1 ))
  (
    args=()
    for x in "${XSD_LIST[@]}"; do args+=(--xsd "$x"); done
    r=0
    "$OXI" validate "${args[@]}" "${XML_OPTS[@]}" "$D/in.xml" \
      >"$D/val_${VAL_IDX}.out" 2>"$D/val_${VAL_IDX}.err" || r=$?
    printf '%s=%d\n' "validate_xsd" "$r" > "$D/rc_val_${VAL_IDX}"
    exit "$r"
  ) & P_VAL+=($!)
fi

# ${A[@]+"${A[@]}"}: before bash 4.4, an empty array is an unbound variable for `set -u`
for spec in ${OTHER_SCHEMAS[@]+"${OTHER_SCHEMAS[@]}"}; do
  kind=${spec%%:*}
  path=${spec#*:}
  VAL_IDX=$(( VAL_IDX + 1 ))
  (
    args=("--$kind" "$path")
    if [[ $kind == "dtd" && -n $DTD_ROOT ]];     then args+=(--dtd-root "$DTD_ROOT"); fi
    if [[ $kind == "schematron" && -n $PHASE ]]; then args+=(--phase "$PHASE"); fi
    r=0
    "$OXI" validate "${args[@]}" "${XML_OPTS[@]}" "$D/in.xml" \
      >"$D/val_${VAL_IDX}.out" 2>"$D/val_${VAL_IDX}.err" || r=$?
    printf '%s=%d\n' "validate_${kind}" "$r" > "$D/rc_val_${VAL_IDX}"
    exit "$r"
  ) & P_VAL+=($!)
done

# ==============================================================================
# Stage 3: seven parallel branches, one of them feeding an eighth
#   [3/10] fmt (--indent 2, --preserve-space)
#   [4/10] canon (c14n11 --with-comments, exc-c14n, rdfc10)
#   [5/10] query (--xpath --version 3.1, --xquery)
#   [6/10] transform (--xsl --param)
#   [7/10] convert (RDF through three formats; --results xml -> json -> tsv)
#   [8/10] hdt (build here; stats and dump in stage 4)
# Every branch reads its pipe to the end, even after a failure: tee must never block.
# ==============================================================================
P_DAG=()

# --- Reader of f_rdfc_dir, started before its writer: RDF/XML -> RDFC-1.0 -> hash ---
{
  r=0
  "$OXI" canon --algorithm rdfc10 --from rdfxml "${COMMON_OPTS[@]}" - \
    2>"$D/rdfc_dir.err" | _sha256 >"$D/hash.rdfc.direct" || r=$?
  cat >/dev/null
  printf 'canon_rdfc_direct=%d\n' "$r" > "$D/rc_canon_rdfc_direct"
  exit "$r"
} < "$D/f_rdfc_dir" & P_DAG+=($!)

# --- Branch 1: fmt --indent 2 ---
{
  r=0
  "$OXI" fmt "${XML_OPTS[@]}" --indent 2 - >"$D/fmt.pretty.xml" 2>"$D/fmt.pretty.err" || r=$?
  cat >/dev/null
  printf 'fmt_indent2=%d\n' "$r" > "$D/rc_fmt_indent2"
  exit "$r"
} < "$D/f_ind" & P_DAG+=($!)

# --- Branch 2: fmt --preserve-space ---
{
  r=0
  "$OXI" fmt "${XML_OPTS[@]}" --preserve-space - >"$D/fmt.compact.xml" 2>"$D/fmt.compact.err" || r=$?
  cat >/dev/null
  printf 'fmt_preserve=%d\n' "$r" > "$D/rc_fmt_preserve"
  exit "$r"
} < "$D/f_pre" & P_DAG+=($!)

# --- Branch 3: canon --algorithm c14n11 --with-comments ---
{
  r=0
  "$OXI" canon --algorithm c14n11 --with-comments "${XML_OPTS[@]}" - \
    2>"$D/c14n11.err" | _sha256 >"$D/hash.c14n11" || r=$?
  cat >/dev/null
  printf 'canon_c14n11=%d\n' "$r" > "$D/rc_canon_c14n11"
  exit "$r"
} < "$D/f_c14n11" & P_DAG+=($!)

# --- Branch 4: canon --algorithm exc-c14n (without comments) ---
{
  r=0
  "$OXI" canon --algorithm exc-c14n "${XML_OPTS[@]}" - \
    2>"$D/exc.err" | _sha256 >"$D/hash.exc_c14n" || r=$?
  cat >/dev/null
  printf 'canon_exc=%d\n' "$r" > "$D/rc_canon_exc"
  exit "$r"
} < "$D/f_exc" & P_DAG+=($!)

# --- Branch 5: query --xpath --version 3.1 ---
{
  r=0
  "$OXI" query --xpath 'concat(local-name(/*), "|", count(//*), "|", count(//@*))' \
    --version 3.1 "${XML_OPTS[@]}" - >"$D/xpath.out" 2>"$D/xpath.err" || r=$?
  cat >/dev/null
  printf 'query_xpath31=%d\n' "$r" > "$D/rc_query_xpath31"
  exit "$r"
} < "$D/f_xpath" & P_DAG+=($!)

# --- Branch 6: query --xquery -> convert --results json -> convert --results tsv ---
{
  r=0
  "$OXI" query --xquery "$D/to_srx.xq" "${XML_OPTS[@]}" - 2>"$D/xq.err" \
    | "$OXI" convert --results json --from xml "${COMMON_OPTS[@]}" - 2>"$D/srj.err" \
    | "$OXI" convert --results tsv --from json "${COMMON_OPTS[@]}" - >"$D/srx.tsv" 2>"$D/tsv.err" \
    || r=$?
  cat >/dev/null
  printf 'xquery_results_tsv=%d\n' "$r" > "$D/rc_xquery_results_tsv"
  exit "$r"
} < "$D/f_xq" & P_DAG+=($!)

# --- Branch 7: transform -> tee(f_rdfc_dir) -> convert (RDF/XML -> Turtle -> JSON-LD -> N-Triples) -> hdt build ---
{
  r=0
  "$OXI" transform --xsl "$D/to_rdf.xsl" --param "run_id=$RUN_ID" "${XML_OPTS[@]}" - 2>"$D/xsl.err" \
    | tee "$D/f_rdfc_dir" \
    | "$OXI" convert --from rdfxml --to turtle "${COMMON_OPTS[@]}" - 2>"$D/c_ttl.err" \
    | "$OXI" convert --from turtle --to jsonld "${COMMON_OPTS[@]}" - 2>"$D/c_jld.err" \
    | "$OXI" convert --from jsonld --to ntriples "${COMMON_OPTS[@]}" - 2>"$D/c_nt.err" \
    | "$OXI" hdt build --output "$D/graph.hdt" --from ntriples - >"$D/hdt_build.out" 2>"$D/hdt_build.err" \
    || r=$?
  cat >/dev/null
  printf 'xsl_rdf_hdt_build=%d\n' "$r" > "$D/rc_xsl_rdf_hdt_build"
  exit "$r"
} < "$D/f_xsl" & P_DAG+=($!)

# One pass over the document feeds all seven branches
tee "$D/f_ind" "$D/f_pre" "$D/f_c14n11" "$D/f_exc" "$D/f_xpath" "$D/f_xq" "$D/f_xsl" \
  >/dev/null < "$D/in.xml"

for p in ${P_VAL[@]+"${P_VAL[@]}"} "${P_DAG[@]}"; do
  rc=0; wait "$p" || rc=$?
  BM=$(( BM | $(map_rc "$rc") ))
done

# ==============================================================================
# Stage 4: hdt stats, and hdt dump -> RDFC-1.0: is it still the same graph?
# ==============================================================================
hdt_proof="SKIPPED (no HDT file)"
if [[ -s "$D/graph.hdt" ]]; then
  rc=0
  "$OXI" hdt stats "$D/graph.hdt" >"$D/hdt.stats" 2>"$D/hdt.stats.err" || rc=$?
  rec_rc "hdt_stats" "$rc"
  BM=$(( BM | $(map_rc "$rc") ))

  rc=0
  "$OXI" hdt dump "$D/graph.hdt" 2>"$D/hdt.dump.err" \
    | "$OXI" canon --algorithm rdfc10 --from ntriples "${COMMON_OPTS[@]}" - 2>"$D/rdfc_hdt.err" \
    | _sha256 >"$D/hash.rdfc.hdt" || rc=$?
  rec_rc "hdt_dump_rdfc" "$rc"
  BM=$(( BM | $(map_rc "$rc") ))

  # Two failures would leave two equal hashes, those of an empty output: that proves nothing
  if (( rc != 0 )) || ! grep -qx 'canon_rdfc_direct=0' "$D/rc_canon_rdfc_direct"; then
    hdt_proof="FAILED (a graph could not be canonicalized)"
  elif [[ $(cat "$D/hash.rdfc.direct") == "$(cat "$D/hash.rdfc.hdt")" ]]; then
    hdt_proof="MATCH (blank-node isomorphic)"
  else
    hdt_proof="MISMATCH"
    BM=$(( BM | 2 ))
  fi
fi

# ==============================================================================
# Stage 5: [9/10] oxixml svg, three readers in parallel (lint, --stats, --min)
#          [10/10] oxixml sparql --parse (the algebra as SSE, checked with awk)
# ==============================================================================
pretty_bytes=$(wc -c < "$D/fmt.pretty.xml" | tr -d ' ')
compact_bytes=$(wc -c < "$D/fmt.compact.xml" | tr -d ' ')
xpath_summary=$(tr -d '\r\n' < "$D/xpath.out")
tsv_rows=$(( $(wc -l < "$D/srx.tsv" | tr -d ' ') - 1 ))
if (( tsv_rows < 0 )); then tsv_rows=0; fi

# The document itself if it is an SVG, otherwise a small chart of the results
is_svg=$("$OXI" query --version 3.1 --quiet "$D/in.xml" --xpath \
  "boolean(/*[local-name() = 'svg' and namespace-uri() = 'http://www.w3.org/2000/svg'])" \
  2>/dev/null || echo "false")
if [[ $is_svg == "true" && -s "$D/fmt.pretty.xml" ]]; then
  cp "$D/fmt.pretty.xml" "$D/svg_target.xml"
  SVG_SRC="input"
else
  w_bar=$(( tsv_rows * 40 ))
  if (( w_bar > 280 )); then w_bar=280; fi
  if (( w_bar < 40 ));  then w_bar=40;  fi
  cat > "$D/svg_target.xml" <<XML
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 360 56" width="360" height="56">
  <rect x="0" y="0" width="360" height="56" rx="6" fill="#0f172a"/>
  <rect x="12" y="34" width="${w_bar}" height="10" rx="3" fill="#38bdf8"/>
  <text x="12" y="24" fill="#f8fafc">OxiXML | ${xpath_summary} | rows:${tsv_rows}</text>
</svg>
XML
  SVG_SRC="synthesized"
fi

P_TAIL=()
{ r=0; "$OXI" svg "${COMMON_OPTS[@]}" -       >"$D/svg.lint"  2>"$D/svg.lint.err"  || r=$?; cat >/dev/null; printf 'svg_lint=%d\n'  "$r" > "$D/rc_svg_lint";  exit "$r"; } < "$D/f_svg_lint"  & P_TAIL+=($!)
{ r=0; "$OXI" svg "${COMMON_OPTS[@]}" --stats >"$D/svg.stats" 2>"$D/svg.stats.err" || r=$?; cat >/dev/null; printf 'svg_stats=%d\n' "$r" > "$D/rc_svg_stats"; exit "$r"; } < "$D/f_svg_stats" & P_TAIL+=($!)
{ r=0; "$OXI" svg "${COMMON_OPTS[@]}" --min - >"$D/svg.min"   2>"$D/svg.min.err"   || r=$?; cat >/dev/null; printf 'svg_min=%d\n'   "$r" > "$D/rc_svg_min";   exit "$r"; } < "$D/f_svg_min"   & P_TAIL+=($!)

if [[ -n $SPARQL_FILE ]]; then
  cp -- "$SPARQL_FILE" "$D/query.rq"
else
  cat > "$D/query.rq" <<RQ
PREFIX ox: <urn:oxixml:meta#>
SELECT ?doc ?root (COUNT(?m) AS ?metricNodes) WHERE {
  VALUES (?doc ?pretty ?compact) { (<urn:oxixml:doc:root> ${pretty_bytes} ${compact_bytes}) }
  ?doc ox:rootName ?root ;
       ox:elemCount ?elems ;
       ox:metrics ?m .
  OPTIONAL { ?m ox:attrCount ?attrs . }
  FILTER(?elems > 0 && ?pretty >= ?compact)
}
GROUP BY ?doc ?root
HAVING (COUNT(?m) >= 1)
RQ
fi

(
  r=0
  "$OXI" sparql "${COMMON_OPTS[@]}" --parse - < "$D/query.rq" >"$D/sparql.sse" 2>"$D/sparql.err" || r=$?
  printf 'sparql_parse=%d\n' "$r" > "$D/rc_sparql_parse"
  exit "$r"
) & P_TAIL+=($!)

tee "$D/f_svg_lint" "$D/f_svg_stats" "$D/f_svg_min" >/dev/null < "$D/svg_target.xml"
for p in "${P_TAIL[@]}"; do
  rc=0; wait "$p" || rc=$?
  BM=$(( BM | $(map_rc "$rc") ))
done

# Depth, balance and operators of the algebra; parentheses in strings and IRIs do not count
SSE_METRICS=$(awk '
{
  line = $0; n = length(line)
  for (i = 1; i <= n; i++) {
    c = substr(line, i, 1)
    if (in_str) { if (esc) esc = 0; else if (c == "\\") esc = 1; else if (c == "\"") in_str = 0; continue }
    if (in_iri) { if (c == ">") in_iri = 0; continue }
    if (c == "\"") { in_str = 1; continue }
    if (c == "<")  { in_iri = 1; continue }
    if (c == "(") {
      d++; if (d > maxd) maxd = d
      rest = substr(line, i + 1)
      if (match(rest, /^[A-Za-z0-9_-]+/)) {
        op = substr(rest, RSTART, RLENGTH)
        if (!seen[op]++) ops = (ops ? ops "," : "") op
      }
    } else if (c == ")") { d--; if (d < 0) unbal = 1 }
  }
}
END {
  if (d != 0) unbal = 1
  printf "depth=%d balanced=%s ops=%s", maxd, (unbal ? "no" : "yes"), (ops ? ops : "none")
}' "$D/sparql.sse")

# ==============================================================================
# The report
# ==============================================================================
version=$("$OXI" --version)
xml_decl=$(head -n 1 "$D/fmt.pretty.xml")
svg_min_bytes=$(wc -c < "$D/svg.min" | tr -d ' ')
c14n11_h=$(cat "$D/hash.c14n11")
exc_h=$(cat "$D/hash.exc_c14n")
rdfc_dir_h=$(cat "$D/hash.rdfc.direct")
rdfc_hdt_h=$(cat "$D/hash.rdfc.hdt" 2>/dev/null || echo "-")
stage_rcs=$(cat "$D"/rc_* | sort | tr '\n' ' ')

cat <<EOF
=== $version: ten subcommands, one audit ===
status_bitmask   : $BM (0=ok, bit0=command line, bit1=processing, bit2=invalid)
stage_rcs        : ${stage_rcs% }
utf8_xml_decl    : $xml_decl
fmt_bytes        : indent2=${pretty_bytes}B  preserve_space=${compact_bytes}B
xpath_3_1        : $xpath_summary
xml_c14n11_sha   : ${c14n11_h:0:24}... (with comments)
xml_excc14n_sha  : ${exc_h:0:24}... (without comments)
rdfc10_direct    : ${rdfc_dir_h:0:24}...
rdfc10_via_hdt   : ${rdfc_hdt_h:0:24}...
rdfc10_proof     : $hdt_proof
svg_audit        : src=$SVG_SRC  min_bytes=${svg_min_bytes}B
sparql_sse       : $SSE_METRICS
--- XQuery 3.1 -> SPARQL Results (XML -> JSON -> TSV) ---
$(cat "$D/srx.tsv")
--- HDT stats ---
$(cat "$D/hdt.stats" 2>/dev/null || echo "(no HDT file)")
--- SVG stats (excerpt) ---
$(head -n 6 "$D/svg.stats")
EOF

# After a failure, everything the failed branches had to say
if (( BM != 0 )); then
  printf '\n--- diagnostics ---\n' >&2
  for f in "$D"/*.err "$D"/val_*.out "$D"/svg.lint; do
    if [[ -s $f ]]; then
      printf '[%s]\n' "$(basename "$f")" >&2
      cat "$f" >&2
    fi
  done
fi

exit $(( BM & 1 ? 1 : (BM & 2 ? 2 : (BM & 4 ? 3 : 0)) ))
