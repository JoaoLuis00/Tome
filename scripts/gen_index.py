#!/usr/bin/env python3
"""Generate compact, grep-friendly codebase indexes in `.agents/index/`.

Outputs:
  - .agents/index/symbols.tsv  Rust pub/pub(crate) symbols, TS exports, Svelte components/fns
  - .agents/index/routes.tsv   Axum HTTP routes across src/app/server.rs & src/app/server/*.rs
  - .agents/index/tables.tsv   SQLite tables & columns from src/app/storage/migrations.rs
  - .agents/index/slices.md    Layer directory map, grouped module summaries, and >1k-LOC files

Zero external dependencies (Python 3 stdlib only); runs in <1s inside the sandbox.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT_DIR = ROOT / ".agents" / "index"

MAX_SIG_LEN = 140


def rel_path(path: Path) -> str:
    return path.relative_to(ROOT).as_posix()


def collapse_ws(text: str) -> str:
    return re.sub(r"\s+", " ", text).strip()


def truncate(text: str, limit: int = MAX_SIG_LEN) -> str:
    if len(text) <= limit:
        return text
    return text[: limit - 1].rstrip() + "…"


# ---------------------------------------------------------------------------
# 1. Rust symbols
# ---------------------------------------------------------------------------

RE_RUST_IMPL = re.compile(
    r"^\s*(?:unsafe\s+)?impl\b(?:<[^>]*>)?\s+(?:(?P<trait>[A-Za-z0-9_:<>,\s]+?)\s+for\s+)?(?P<target>[A-Za-z_][A-Za-z0-9_:]*)"
)
RE_RUST_FN = re.compile(
    r"^\s*(?P<vis>pub(?:\([^)]*\))?)\s+(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\b"
)
RE_RUST_PRIV_ASYNC_FN = re.compile(
    r"^async\s+fn\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\b"
)
RE_RUST_ITEM = re.compile(
    r"^\s*(?P<vis>pub(?:\([^)]*\))?)\s+(?P<kind>struct|enum|trait|type)\s+(?P<name>[A-Za-z_][A-Za-z0-9_]*)\b"
)
RE_RUST_INLINE_TEST_MOD = re.compile(r"^#\[cfg\(test\)\]\s*$")
RE_RUST_MOD_OPEN = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{")


def collect_signature(lines: list[str], start_idx: int, stop_chars: str = "{;") -> str:
    parts: list[str] = []
    for line in lines[start_idx : start_idx + 12]:
        stripped = line.split("//", 1)[0].strip()
        if not stripped:
            continue
        cut = len(stripped)
        found = False
        for ch in stop_chars:
            pos = stripped.find(ch)
            if pos != -1 and pos < cut:
                cut = pos
                found = True
        parts.append(stripped[:cut].strip())
        if found:
            break
    return truncate(collapse_ws(" ".join(p for p in parts if p)))


def scan_rust_file(path: Path) -> list[tuple[str, str, str, str]]:
    rows: list[tuple[str, str, str, str]] = []
    rp = rel_path(path)
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()

    brace_depth = 0
    impl_stack: list[tuple[int, str]] = []
    pending_impl: str | None = None

    for idx, line in enumerate(lines):
        if RE_RUST_INLINE_TEST_MOD.match(line):
            # Stop only for inline `#[cfg(test)] mod ... {`, not `#[cfg(test)] mod tests;`.
            lookahead = lines[idx + 1 : idx + 4]
            if any(RE_RUST_MOD_OPEN.match(l) for l in lookahead):
                break

        code = line.split("//", 1)[0]
        # Drop string literals before counting braces to avoid skew.
        code_no_str = re.sub(r'"(?:\\.|[^"\\])*"', '""', code)

        # Pop impl scopes whose closing brace we already passed.
        while impl_stack and brace_depth < impl_stack[-1][0]:
            impl_stack.pop()

        if brace_depth == 0:
            m_impl = RE_RUST_IMPL.match(code)
            if m_impl:
                pending_impl = m_impl.group("target").split("::")[-1]

        m_fn = RE_RUST_FN.match(code)
        if m_fn and rp != "src/domain/macros.rs":
            name = m_fn.group("name")
            if impl_stack:
                qual = f"{impl_stack[-1][1]}::{name}"
                kind = "method"
            else:
                qual = name
                kind = "fn"
            sig = collect_signature(lines, idx, "{;")
            rows.append((f"{rp}:{idx + 1}", kind, qual, sig))
        elif brace_depth == 0 and rp.startswith("src/app/server/") and RE_RUST_PRIV_ASYNC_FN.match(code):
            name = RE_RUST_PRIV_ASYNC_FN.match(code).group("name")
            sig = collect_signature(lines, idx, "{;")
            rows.append((f"{rp}:{idx + 1}", "handler", name, sig))
        else:
            m_item = RE_RUST_ITEM.match(code)
            if m_item and rp != "src/domain/macros.rs":
                kind = m_item.group("kind")
                name = m_item.group("name")
                sig = collect_signature(lines, idx, "{;")
                rows.append((f"{rp}:{idx + 1}", kind, name, sig))

        opens = code_no_str.count("{")
        closes = code_no_str.count("}")
        if pending_impl is not None and opens > 0:
            impl_stack.append((brace_depth + 1, pending_impl))
            pending_impl = None
        brace_depth = max(0, brace_depth + opens - closes)
        while impl_stack and brace_depth < impl_stack[-1][0]:
            impl_stack.pop()

    return rows


# ---------------------------------------------------------------------------
# 2. TypeScript & Svelte symbols
# ---------------------------------------------------------------------------

RE_TS_EXPORT = re.compile(
    r"^\s*export\s+(?:default\s+)?(?:(?P<async>async)\s+)?(?P<kind>function|interface|type|class|const)\s+(?P<name>[A-Za-z_$][A-Za-z0-9_$]*)\b"
)
RE_TS_API_OBJ = re.compile(
    r"^\s*export\s+const\s+(?P<name>(?:[A-Za-z0-9_]*Api|api))\s*=\s*\{"
)
RE_TS_OBJ_METHOD = re.compile(
    r"^\s*(?P<name>[A-Za-z_$][A-Za-z0-9_$]*)\s*:\s*(?:async\s*)?\("
)
RE_TS_OBJ_SHORTHAND = re.compile(
    r"^\s*(?:async\s+)?(?P<name>[A-Za-z_$][A-Za-z0-9_$]*)\s*\("
)
TS_NON_METHODS = {"if", "for", "while", "switch", "catch", "return", "function"}
RE_SVELTE_FN = re.compile(
    r"^\s*(?:export\s+)?(?:async\s+)?function\s+(?P<name>[A-Za-z_$][A-Za-z0-9_$]*)\b"
)
RE_SVELTE_PROPS = re.compile(
    r"let\s*\{(?P<props>[^}]{1,400})\}\s*(?::[^=]+)?=\s*\$props\s*\(", re.DOTALL
)


def collect_ts_arrow_sig(lines: list[str], start_idx: int) -> str:
    parts: list[str] = []
    for line in lines[start_idx : start_idx + 8]:
        stripped = line.split("//", 1)[0].strip()
        if not stripped:
            continue
        pos = stripped.find("=>")
        if pos != -1:
            parts.append(stripped[: pos + 2].strip())
            break
        parts.append(stripped)
    return truncate(collapse_ws(" ".join(p for p in parts if p)))


def scan_ts_file(path: Path) -> list[tuple[str, str, str, str]]:
    rows: list[tuple[str, str, str, str]] = []
    rp = rel_path(path)
    lines = path.read_text(encoding="utf-8", errors="replace").splitlines()
    api_obj: str | None = None
    api_depth = 0

    for idx, line in enumerate(lines):
        code = line.split("//", 1)[0]
        code_no_str = re.sub(r"'(?:\\.|[^'\\])*'|\"(?:\\.|[^\"\\])*\"|`(?:\\.|[^`\\])*`", '""', code)

        if api_obj is not None:
            if api_depth == 1:
                m_prop = RE_TS_OBJ_METHOD.match(code) or RE_TS_OBJ_SHORTHAND.match(code)
                if m_prop and m_prop.group("name") not in TS_NON_METHODS:
                    mname = m_prop.group("name")
                    sig = collect_ts_arrow_sig(lines, idx)
                    rows.append((f"{rp}:{idx + 1}", "ts-method", f"{api_obj}.{mname}", sig))
            api_depth += code_no_str.count("{") - code_no_str.count("}")
            if api_depth <= 0:
                api_obj = None
                api_depth = 0
            continue

        m = RE_TS_EXPORT.match(line)
        if not m:
            continue
        kind = m.group("kind")
        name = m.group("name")
        stop = "{;" if kind in ("function", "interface", "class") else "=;"
        sig = collect_signature(lines, idx, stop)
        rows.append((f"{rp}:{idx + 1}", f"ts-{kind}", name, sig))

        m_api = RE_TS_API_OBJ.match(code)
        if m_api:
            api_obj = m_api.group("name")
            api_depth = code_no_str.count("{") - code_no_str.count("}")
            if api_depth <= 0:
                api_obj = None
                api_depth = 0

    return rows


def scan_svelte_file(path: Path) -> list[tuple[str, str, str, str]]:
    rows: list[tuple[str, str, str, str]] = []
    rp = rel_path(path)
    text = path.read_text(encoding="utf-8", errors="replace")
    lines = text.splitlines()

    props_summary = ""
    m_props = RE_SVELTE_PROPS.search(text)
    if m_props:
        raw_props = collapse_ws(m_props.group("props"))
        prop_names = [
            p.split("=", 1)[0].split(":", 1)[0].strip()
            for p in raw_props.split(",")
            if p.strip()
        ]
        props_summary = truncate(f"props({', '.join(prop_names)})")

    rows.append((f"{rp}:1", "component", path.stem, props_summary or f"{len(lines)} lines"))

    in_script = False
    for idx, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("<script"):
            in_script = True
            continue
        if stripped.startswith("</script>"):
            in_script = False
            continue
        if not in_script:
            continue
        m_fn = RE_SVELTE_FN.match(line)
        if m_fn:
            name = m_fn.group("name")
            sig = collect_signature(lines, idx, "{")
            rows.append((f"{rp}:{idx + 1}", "svelte-fn", f"{path.stem}::{name}", sig))
    return rows


def build_symbols() -> list[tuple[str, str, str, str]]:
    rows: list[tuple[str, str, str, str]] = []
    src_dir = ROOT / "src"
    for path in sorted(src_dir.rglob("*.rs")):
        if path.name in ("tests.rs", "test_support.rs", "test_fixtures.rs"):
            continue
        if "tests" in path.relative_to(src_dir).parts:
            continue
        rows.extend(scan_rust_file(path))

    web_src = ROOT / "web" / "src"
    if web_src.is_dir():
        for path in sorted(web_src.rglob("*.ts")):
            if path.name.endswith(".test.ts") or path.name.endswith(".d.ts"):
                continue
            rows.extend(scan_ts_file(path))
        for path in sorted(web_src.rglob("*.svelte")):
            rows.extend(scan_svelte_file(path))

    return rows


# ---------------------------------------------------------------------------
# 3. Axum HTTP routes
# ---------------------------------------------------------------------------

RE_ROUTE_METHOD = re.compile(
    r"\b(?P<method>get|post|put|patch|delete)\s*\(\s*(?P<handler>[A-Za-z0-9_:<>]+)\s*\)"
)


def extract_paren_block(text: str, open_paren_idx: int) -> tuple[str, int]:
    depth = 0
    in_str = False
    escape = False
    for i in range(open_paren_idx, len(text)):
        ch = text[i]
        if in_str:
            if escape:
                escape = False
            elif ch == "\\":
                escape = True
            elif ch == '"':
                in_str = False
            continue
        if ch == '"':
            in_str = True
        elif ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
            if depth == 0:
                return text[open_paren_idx + 1 : i], i
    return text[open_paren_idx + 1 :], len(text)


def build_routes() -> list[tuple[str, str, str, str]]:
    routes: list[tuple[str, str, str, str]] = []
    candidates = [ROOT / "src" / "app" / "server.rs"]
    server_dir = ROOT / "src" / "app" / "server"
    if server_dir.is_dir():
        candidates.extend(
            sorted(
                p
                for p in server_dir.glob("*.rs")
                if p.name not in ("tests.rs", "test_support.rs")
            )
        )

    for path in candidates:
        if not path.is_file():
            continue
        rp = rel_path(path)
        text = path.read_text(encoding="utf-8", errors="replace")
        # Stop only at inline `#[cfg(test)] mod ... {` blocks, not `#[cfg(test)] mod tests;`.
        m_test = re.search(
            r"(?m)^#\[cfg\(test\)\]\s*\n(?:\s*#\[[^\]]+\]\s*\n)*\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{",
            text,
        )
        if m_test:
            text = text[: m_test.start()]

        for m in re.finditer(r"\.route\s*\(", text):
            open_idx = m.end() - 1
            body, _ = extract_paren_block(text, open_idx)
            line_no = text.count("\n", 0, m.start()) + 1
            m_path = re.search(r'"([^"]+)"', body)
            if not m_path:
                continue
            route_path = m_path.group(1)
            methods = list(RE_ROUTE_METHOD.finditer(body))
            if not methods:
                routes.append(("ANY", route_path, collapse_ws(body), f"{rp}:{line_no}"))
            else:
                for mm in methods:
                    method = mm.group("method").upper()
                    handler = mm.group("handler").replace("::<P>", "")
                    routes.append((method, route_path, handler, f"{rp}:{line_no}"))

    routes.sort(key=lambda r: (r[1], r[0]))
    return routes


# ---------------------------------------------------------------------------
# 4. SQLite tables from migrations.rs
# ---------------------------------------------------------------------------

RE_CREATE_TABLE = re.compile(
    r"CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?P<name>[a-zA-Z_][a-zA-Z0-9_]*)\s*\(",
    re.IGNORECASE,
)
RE_ALTER_ADD_COL = re.compile(
    r"ALTER\s+TABLE\s+(?P<table>[a-zA-Z_][a-zA-Z0-9_]*)\s+ADD\s+COLUMN\s+(?P<col>[a-zA-Z_][a-zA-Z0-9_]*)",
    re.IGNORECASE,
)
RE_USER_VERSION = re.compile(r"PRAGMA\s+user_version\s*=\s*(\d+)", re.IGNORECASE)
SQL_CONSTRAINT_STARTS = {
    "PRIMARY",
    "FOREIGN",
    "UNIQUE",
    "CHECK",
    "CONSTRAINT",
}


def parse_table_columns(body: str) -> list[str]:
    cols: list[str] = []
    # Split top-level comma-separated definitions inside CREATE TABLE (...).
    depth = 0
    buf: list[str] = []
    items: list[str] = []
    for ch in body:
        if ch == "(":
            depth += 1
            buf.append(ch)
        elif ch == ")":
            depth -= 1
            buf.append(ch)
        elif ch == "," and depth == 0:
            items.append("".join(buf))
            buf = []
        else:
            buf.append(ch)
    if buf:
        items.append("".join(buf))

    for raw in items:
        # Strip SQL line comments
        cleaned = re.sub(r"--[^\n]*", "", raw).strip()
        if not cleaned:
            continue
        first_tok = cleaned.split()[0].strip('"`[]')
        if first_tok.upper() in SQL_CONSTRAINT_STARTS:
            continue
        if re.match(r"^[a-zA-Z_][a-zA-Z0-9_]*$", first_tok):
            cols.append(first_tok)
    return cols


def build_tables() -> list[tuple[str, str, str, str]]:
    mig_path = ROOT / "src" / "app" / "storage" / "migrations.rs"
    if not mig_path.is_file():
        return []
    rp = rel_path(mig_path)
    text = mig_path.read_text(encoding="utf-8", errors="replace")

    # Map character offset -> migration version (first PRAGMA user_version >= offset)
    versions = [(m.start(), int(m.group(1))) for m in RE_USER_VERSION.finditer(text)]

    def version_at(pos: int) -> str:
        for vpos, vnum in versions:
            if vpos >= pos:
                return f"v{vnum}"
        return "v?"

    tables: dict[str, tuple[str, str, list[str]]] = {}
    order: list[str] = []

    for m in RE_CREATE_TABLE.finditer(text):
        name = m.group("name")
        line_no = text.count("\n", 0, m.start()) + 1
        body, _ = extract_paren_block(text, m.end() - 1)
        cols = parse_table_columns(body)
        if name not in tables:
            order.append(name)
            tables[name] = (version_at(m.start()), f"{rp}:{line_no}", cols)
        else:
            existing = tables[name][2]
            for c in cols:
                if c not in existing:
                    existing.append(c)

    for m in RE_ALTER_ADD_COL.finditer(text):
        tbl = m.group("table")
        col = m.group("col")
        if tbl in tables and col not in tables[tbl][2]:
            tables[tbl][2].append(col)

    return [
        (name, tables[name][0], tables[name][1], ", ".join(tables[name][2]))
        for name in order
    ]


# ---------------------------------------------------------------------------
# 5. Vertical slices & grouped module summaries (slices.md)
# ---------------------------------------------------------------------------


def extract_module_doc_summary(path: Path, max_lines: int = 16) -> list[str]:
    out: list[str] = []
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines()[:30]:
        if line.startswith("//!"):
            content = line[3:].strip()
            if content and not content.startswith("`"):
                out.append(content)
            if len(out) >= max_lines:
                break
        elif out:
            break
    return out


def list_stems(directory: Path, ext: str, exclude: set[str] | None = None) -> list[str]:
    if not directory.is_dir():
        return []
    excl = exclude or set()
    return sorted(
        p.stem for p in directory.glob(f"*{ext}") if p.name not in excl
    )


def build_slices_md() -> str:
    lines: list[str] = [
        "# Tome Codebase Slices & Landmarks (Auto-Generated)",
        "",
        "Regenerate with `python3 scripts/gen_index.py` (runs sandboxed in <1s).",
        "Query `.agents/index/symbols.tsv`, `routes.tsv`, and `tables.tsv` with `grep` before scanning `src/` or `web/src/`.",
        "",
        "## Layers",
        "",
    ]

    layer_specs = [
        ("Domain (`src/domain/*.rs`)", ROOT / "src/domain", ".rs", {"macros.rs"}),
        ("Engine (`src/engine/*.rs`)", ROOT / "src/engine", ".rs", {"test_fixtures.rs"}),
        ("Storage (`src/app/storage/*.rs`)", ROOT / "src/app/storage", ".rs", {"tests.rs"}),
        ("Server (`src/app/server/*.rs`)", ROOT / "src/app/server", ".rs", {"tests.rs", "test_support.rs"}),
        ("Providers (`src/app/research_providers/*.rs`)", ROOT / "src/app/research_providers", ".rs", set()),
        ("CLI (`src/app/cli/*.rs`)", ROOT / "src/app/cli", ".rs", {"tests.rs"}),
        ("Web Lib (`web/src/lib/*.ts`)", ROOT / "web/src/lib", ".ts", set()),
        ("Web Research Types (`web/src/lib/researchTypes/*.ts`)", ROOT / "web/src/lib/researchTypes", ".ts", set()),
        ("Web Top Components (`web/src/components/*.svelte`)", ROOT / "web/src/components", ".svelte", set()),
        ("Web Hub (`web/src/components/hub/*.svelte`)", ROOT / "web/src/components/hub", ".svelte", set()),
        ("Web Research (`web/src/components/research/*.svelte`)", ROOT / "web/src/components/research", ".svelte", set()),
        ("Web Styles (`web/src/styles/*.css`)", ROOT / "web/src/styles", ".css", set()),
    ]
    for label, directory, ext, excl in layer_specs:
        stems = list_stems(directory, ext, excl)
        lines.append(f"- **{label}** ({len(stems)}): " + ", ".join(f"`{s}`" for s in stems))

    lines.extend(["", "## Grouped Server Module Contents", ""])
    grouped = [
        ROOT / "src/app/server/quant_forensics.rs",
        ROOT / "src/app/server/translational_modality.rs",
        ROOT / "src/app/server/asymmetric_alpha.rs",
        ROOT / "src/app/server/causal_synthesis.rs",
        ROOT / "src/app/server/protocol_forensics.rs",
        ROOT / "src/app/server/forensics.rs",
        ROOT / "src/app/server/scorecard.rs",
        ROOT / "src/app/server/discovery.rs",
    ]
    for path in grouped:
        if not path.is_file():
            continue
        doc = extract_module_doc_summary(path, max_lines=8)
        rp = rel_path(path)
        if doc:
            lines.append(f"- **`{rp}`**: " + " | ".join(doc))
        else:
            lines.append(f"- **`{rp}`**")

    # Large files (>1,000 LOC) warning list so agents use narrow read_file windows.
    large: list[tuple[int, str]] = []
    for base in (ROOT / "src", ROOT / "web" / "src"):
        if not base.is_dir():
            continue
        for p in base.rglob("*"):
            if not p.is_file() or p.suffix not in (".rs", ".ts", ".svelte", ".css"):
                continue
            count = sum(1 for _ in p.open("rb"))
            if count >= 1000:
                large.append((count, rel_path(p)))
    large.sort(reverse=True)

    lines.extend(["", "## Large Files (>= 1,000 LOC — Always Read Narrow Line Slices)", ""])
    for count, rp in large:
        lines.append(f"- `{rp}` ({count} lines)")

    lines.append("")
    return "\n".join(lines)


def write_atomic(path: Path, content: str) -> None:
    tmp = path.with_name(f".{path.name}.tmp.{os.getpid()}")
    tmp.write_text(content, encoding="utf-8")
    os.replace(tmp, path)


def write_tsv(path: Path, header: tuple[str, ...], rows: list[tuple[str, ...]]) -> None:
    buf = ["\t".join(header)]
    for row in rows:
        cleaned = [c.replace("\t", " ").replace("\n", " ") for c in row]
        buf.append("\t".join(cleaned))
    write_atomic(path, "\n".join(buf) + "\n")


INDEX_FILES = ("symbols.tsv", "routes.tsv", "tables.tsv", "slices.md")
WATCH_EXTS = {".rs", ".ts", ".svelte"}


def is_stale() -> bool:
    targets = [OUT_DIR / name for name in INDEX_FILES]
    if not all(p.is_file() for p in targets):
        return True
    oldest_index = min(p.stat().st_mtime for p in targets)

    script_path = Path(__file__).resolve()
    if script_path.stat().st_mtime > oldest_index:
        return True

    for base in (ROOT / "src", ROOT / "web" / "src"):
        if not base.is_dir():
            continue
        for dirpath, _dirnames, filenames in os.walk(base):
            for fname in filenames:
                if os.path.splitext(fname)[1] not in WATCH_EXTS:
                    continue
                fpath = os.path.join(dirpath, fname)
                try:
                    if os.stat(fpath).st_mtime > oldest_index:
                        return True
                except OSError:
                    continue
    return False


def hook_should_run(stdin_text: str) -> bool:
    if not stdin_text.strip():
        return True
    try:
        payload = json.loads(stdin_text)
    except ValueError:
        return True
    if payload.get("hookEventName") == "PostToolUse":
        args = (payload.get("toolCall") or {}).get("args") or {}
        path = args.get("Path") or args.get("path") or ""
        if path and os.path.splitext(path)[1] not in WATCH_EXTS:
            return False
    return True


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate Tome agent codebase indexes.")
    parser.add_argument("--if-stale", action="store_true", help="Skip rebuild if index is newer than all source files.")
    parser.add_argument("--quiet", action="store_true", help="Suppress summary output.")
    parser.add_argument("--hook", action="store_true", help="Antigravity hooks.json mode: read stdin payload and emit `{}`.")
    args = parser.parse_args()

    if args.hook:
        stdin_text = sys.stdin.read() if not sys.stdin.isatty() else ""
        try:
            if hook_should_run(stdin_text) and (not args.if_stale or is_stale()):
                generate(quiet=True)
        except Exception:
            pass
        print("{}")
        return

    if args.if_stale and not is_stale():
        return

    generate(quiet=args.quiet)


def generate(quiet: bool = False) -> None:
    OUT_DIR.mkdir(parents=True, exist_ok=True)

    symbols = build_symbols()
    write_tsv(OUT_DIR / "symbols.tsv", ("location", "kind", "symbol", "signature"), symbols)

    routes = build_routes()
    write_tsv(OUT_DIR / "routes.tsv", ("method", "path", "handler", "location"), routes)

    tables = build_tables()
    write_tsv(OUT_DIR / "tables.tsv", ("table", "version", "location", "columns"), tables)

    slices_md = build_slices_md()
    write_atomic(OUT_DIR / "slices.md", slices_md)

    if not quiet:
        print(
            f"Indexed {len(symbols)} symbols, {len(routes)} routes, {len(tables)} tables -> {rel_path(OUT_DIR)}/"
        )


if __name__ == "__main__":
    main()
