"""Runs the program of the package oxixml that is installed

    python wheel.py 0.2.2

The number is the version that the package has to have. pypi-publish.yml calls this for each
wheel before it is published.
"""

import importlib.metadata
import pathlib
import subprocess
import sys
import tempfile

XSLT = """<xsl:stylesheet version="3.0" xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
<xsl:output omit-xml-declaration="yes"/>
<xsl:template match="/"><n><xsl:value-of select="sum(//b)"/></n></xsl:template>
</xsl:stylesheet>"""

FILES = {
    "schema.rnc": "start = element a { element b { xsd:integer }+ }",
    "sheet.xsl": XSLT,
    "日本 語.xml": "<a><b>1</b><b>2</b></a>",
}

# What the program is given: the arguments and the standard input. What it has to do: the exit
# status, and a part of what it writes.
RUNS = [
    (["fmt", "-"], "<a><b>日本語 é</b></a>", 0, "<a>\n  <b>日本語 é</b>\n</a>\n"),
    (["fmt", "日本 語.xml"], "", 0, "<a>\n  <b>1</b>\n  <b>2</b>\n</a>\n"),
    (["lint", "-"], "<a><b></a>", 3, "<stdin>:1:7: error: "),
    (["lint", "missing.xml"], "", 2, "missing.xml"),
    (["lint", "--nonsense", "-"], "<a/>", 1, "--nonsense"),
    (["validate", "--rnc", "schema.rnc", "日本 語.xml"], "", 0, "valid"),
    (["validate", "--rnc", "schema.rnc", "-"], "<a><b>x</b></a>", 3, "error"),
    (["transform", "--xsl", "sheet.xsl", "日本 語.xml"], "", 0, "<n>3</n>"),
    (["query", "--xpath", "count(//b)", "日本 語.xml"], "", 0, "2"),
    (["canon", "--algorithm", "c14n", "-"], "<a c='1' b='2'/>", 0, '<a b="2" c="1"></a>'),
    (["svg", "--deny-warnings", "-"], "<svg xmlns='http://www.w3.org/2000/svg' widht='1'/>", 3, "widht"),
]


def main(version):
    package = importlib.metadata.distribution("oxixml")
    if package.version != version:
        sys.exit(f"the package is {package.version}, and not {version}")
    programs = [file for file in package.files if file.stem == "oxixml"]
    if len(programs) != 1 or not any(file.name == "LICENSE" for file in package.files):
        sys.exit(f"the package has no program or no licence: {[str(file) for file in package.files]}")
    program = pathlib.Path(package.locate_file(programs[0])).resolve()

    failed = 0
    with tempfile.TemporaryDirectory() as directory:
        for name, text in FILES.items():
            (pathlib.Path(directory) / name).write_text(text, encoding="utf-8")
        for arguments, text, status, part in [(["--version"], "", 0, f"oxixml {version}\n"), *RUNS]:
            result = subprocess.run(
                [program, *arguments], input=text.encode(), capture_output=True, cwd=directory
            )
            output = (result.stdout + result.stderr).decode()
            is_good = result.returncode == status and part in output
            print("ok    " if is_good else "FAILED", ascii(" ".join(arguments)), flush=True)
            if not is_good:
                failed += 1
                print(f"exit status {result.returncode} in place of {status}: {output!a}")
    sys.exit(1 if failed else 0)


main(*sys.argv[1:])
