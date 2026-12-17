#!/usr/bin/env python3
"""Generate checked-in Rust option accessors from the reviewed local snapshot."""

import argparse
from dataclasses import dataclass
import json
from pathlib import Path
import re
import subprocess
import sys

SOURCE_REPOSITORY = "https://github.com/zigai/gotmux"
SOURCE_COMMIT = "04a0043c340b2b7a9841305ece8a3936018ff1bc"
SOURCE_PATH = "internal/schema/options.json"
ROOT = Path(__file__).resolve().parent.parent
SCHEMA = ROOT / "schema/options.json"
OUTPUT = ROOT / "src/options/accessors.rs"
RECEIVERS = {"PaneOptions", "ServerOptions", "SessionOptions", "WindowOptions"}
SCOPES = {"ScopePane": "Pane", "ScopeServer": "Server", "ScopeSession": "Session", "ScopeWindow": "Window"}
KEYWORDS = set("as async await break const continue dyn else enum extern false fn for gen if impl in let loop match mod move mut pub ref return static struct trait true type unsafe use where while abstract become box do final macro override priv typeof unsized virtual yield try union".split())
FORBIDDEN = {"self", "Self", "super", "crate"}
GENERIC_METHODS = set("get text set set_with unset unset_with user set_user set_user_with unset_user unset_user_with list list_with array update_array".split())
CONSTRUCTORS = {"ServerOptions": {"new"}, "SessionOptions": {"global", "session"}, "WindowOptions": {"global", "window"}, "PaneOptions": {"new"}}
RESERVED_TYPES = RECEIVERS | set("Scope OptionValue OptionTarget OptionEntry ArrayEntry ArrayUpdate ArrayUpdateResult SetOptionOptions UnsetOptionOptions ListOptionOptions Error Result Key String".split())


def snake_case(name: str) -> str:
    name = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    return re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name).lower()


def identifier(name: str) -> str:
    if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name) or name == "_" or name in FORBIDDEN:
        raise ValueError(f"invalid Rust identifier: {name!r}")
    return f"r#{name}" if name in KEYWORDS else name


def variant_name(enum: str, constant: str) -> str:
    if not constant.startswith(enum):
        raise ValueError(f"choice constant {constant!r} lacks type prefix {enum!r}")
    suffix = constant[len(enum):]
    words = snake_case(suffix).split("_")
    name = "".join(word[:1].upper() + word[1:] for word in words)
    if name[:1].isdigit():
        name = "Value" + name
    return identifier(name)


def rust_string(value: str) -> str:
    escaped = []
    for char in value:
        if char in {'"', "\\"}:
            escaped.append("\\" + char)
        elif ord(char) < 32 or ord(char) == 127:
            escaped.append(f"\\u{{{ord(char):x}}}")
        else:
            escaped.append(char)
    return '"' + "".join(escaped) + '"'


@dataclass(frozen=True)
class Field:
    method: str
    name: str
    kind: str
    minimum: int
    maximum: int


@dataclass(frozen=True)
class Schema:
    fields: dict[str, list[Field]]
    enums: dict[str, list[tuple[str, str]]]
    scopes: dict[str, str]


def parse_schema(raw: dict) -> Schema:
    if set(raw["fields"]) != RECEIVERS or set(raw["scopes"]) != set(SCOPES):
        raise ValueError("unexpected receiver or native scope set")
    enums = {}
    types = set(RESERVED_TYPES)
    for name, choices in sorted(raw["enums"].items()):
        identifier(name)
        if name in types:
            raise ValueError(f"type collision: {name}")
        types.add(name)
        variants = {"Unknown"}
        values = set()
        entries = []
        if not choices:
            raise ValueError(f"empty choice type: {name}")
        for constant, value in sorted(choices.items()):
            variant = variant_name(name, constant)
            if variant in variants or value in values:
                raise ValueError(f"choice collision: {name}.{variant}")
            if not isinstance(value, str) or "\0" in value:
                raise ValueError(f"invalid choice value: {name}.{variant}")
            variants.add(variant)
            values.add(value)
            entries.append((variant, value))
        enums[name] = entries
    fields = {}
    for receiver, entries in sorted(raw["fields"].items()):
        methods = GENERIC_METHODS | CONSTRUCTORS[receiver]
        names = set()
        fields[receiver] = []
        for entry in entries:
            method = snake_case(entry["method"])
            identifier(method)
            generated = {method, "set_" + method, "unset_" + method}
            if methods & generated or entry["name"] in names:
                raise ValueError(f"method or wire-name collision in {receiver}: {method}")
            methods |= generated
            names.add(entry["name"])
            if not re.fullmatch(r"[a-zA-Z0-9_-]+", entry["name"]):
                raise ValueError(f"invalid wire name: {entry['name']!r}")
            kind = entry["type"]
            if kind not in {"string", "bool", "int", "Key"} and kind not in enums:
                raise ValueError(f"unknown type: {kind}")
            low, high = entry["min"], entry["max"]
            if type(low) is not int or type(high) is not int or not -(1 << 63) <= low <= high < (1 << 63):
                raise ValueError(f"invalid bounds: {receiver}.{method}")
            if kind != "int" and (low != 0 or high != 0):
                raise ValueError(f"bounds on noninteger: {receiver}.{method}")
            fields[receiver].append(Field(method, entry["name"], kind, low, high))
        fields[receiver].sort(key=lambda field: field.method)
    scopes = {}
    for scope, names in sorted(raw["scopes"].items()):
        for name in sorted(names):
            if name in scopes:
                raise ValueError(f"duplicate native option: {name}")
            scopes[name] = SCOPES[scope]
    return Schema(fields, enums, scopes)


HELPERS = '''
fn parse_bool(value: String) -> Result<bool> {
    match value.as_str() {
        "on" | "1" => return Ok(true),
        "off" | "0" => return Ok(false),
        _ => return Err(Error::Protocol(format!("invalid boolean option value: {value:?}"))),
    }
}

fn parse_integer(value: String, minimum: i64, maximum: i64) -> Result<i64> {
    let number = value.parse::<i64>().map_err(|source| {
        return Error::protocol_source(format!("invalid integer option value: {value:?}"), source);
    })?;
    if !(minimum..=maximum).contains(&number) {
        return Err(Error::Protocol(format!("option value {number} outside {minimum}..={maximum}")));
    }
    return Ok(number);
}

fn validate_integer(value: i64, minimum: i64, maximum: i64) -> Result<()> {
    if !(minimum..=maximum).contains(&value) {
        return Err(Error::InvalidArgument(format!("option value {value} outside {minimum}..={maximum}")));
    }
    return Ok(());
}

fn parse_key(value: String) -> Result<Key> {
    return Key::try_from(value).map_err(|source| return Error::protocol_source("invalid key option value", source));
}
'''


def render(raw: dict) -> str:
    schema = parse_schema(raw)
    lines = [
        "//! Generated typed option accessors. Do not edit; run `tools/generate_options.py`.",
        f"// Source repository: {SOURCE_REPOSITORY}",
        f"// Source commit: {SOURCE_COMMIT}",
        f"// Source path: {SOURCE_PATH}",
        "", "use super::{OptionValue, PaneOptions, Scope, ServerOptions, SessionOptions, WindowOptions};",
        "use crate::error::{Error, Result};", "use crate::input::Key;", HELPERS,
    ]
    for enum, choices in schema.enums.items():
        lines += [f"/// Values for the `{enum}` option choice.", "#[derive(Debug, Clone, PartialEq, Eq, Hash)]", f"pub enum {enum} {{"]
        for variant, value in choices:
            lines += [f"    /// The `{value}` value.", f"    {variant},"]
        lines += ["    /// A native value unknown to this schema; readable but not settable.", "    Unknown(String),", "}", f"impl {enum} {{", "    fn from_wire(value: String) -> Self {", "        return match value.as_str() {"]
        lines += [f"            {rust_string(value)} => Self::{variant}," for variant, value in choices]
        lines += ["            _ => Self::Unknown(value),", "        };", "    }", "    fn setting(&self) -> Result<&str> {", "        match self {"]
        lines += [f"            Self::{variant} => return Ok({rust_string(value)})," for variant, value in choices]
        lines += ["            Self::Unknown(_) => return Err(Error::InvalidArgument(\"unknown option choice cannot be set\".into())),", "        }", "    }", "}"]
    for receiver, fields in schema.fields.items():
        lines += [f"impl {receiver} {{"]
        for field in fields:
            method, wire, kind = field.method, rust_string(field.name), field.kind
            output = {"string": "String", "int": "i64"}.get(kind, kind)
            argument = {"string": "&str", "Key": "&Key"}.get(kind, kind if kind in {"int", "bool"} else "&" + kind)
            if kind == "int":
                argument = "i64"
            if kind == "string":
                get = f"self.text({wire})"
                set_body = f"return self.set({wire}, value);"
            else:
                parser = {"bool": "parse_bool", "Key": "parse_key", "int": f"|value| {{ return parse_integer(value, {field.minimum:_}, {field.maximum:_}); }}"}.get(kind, f"|value| {{ return Ok({kind}::from_wire(value)); }}")
                get = f"self.text({wire})?.try_map({parser})"
                if kind == "int":
                    set_body = f"validate_integer(value, {field.minimum:_}, {field.maximum:_})?;\n        return self.set({wire}, value.to_string());"
                elif kind == "bool":
                    set_body = f'return self.set({wire}, if value {{ "on" }} else {{ "off" }});'
                elif kind == "Key":
                    set_body = f"return self.set({wire}, value.as_str());"
                else:
                    set_body = f"return self.set({wire}, value.setting()?);"
            lines += [f"    /// Reads local, effective and origin values of `{field.name}`.", "    ///", "    /// # Errors", "    /// Returns query or malformed-value errors.", f"    pub fn {identifier(method)}(&self) -> Result<OptionValue<{output}>> {{", f"        return {get};", "    }", f"    /// Sets `{field.name}`.", "    ///", "    /// # Errors", "    /// Returns validation or native mutation errors.", f"    pub fn {identifier('set_' + method)}(&self, value: {argument}) -> Result<()> {{", f"        {set_body}", "    }", f"    /// Unsets the local `{field.name}` value, restoring inheritance.", "    ///", "    /// # Errors", "    /// Returns validation or native mutation errors.", f"    pub fn {identifier('unset_' + method)}(&self) -> Result<()> {{", f"        return self.unset({wire});", "    }"]
        lines += ["}"]
    lines += ["pub(super) fn native_scope(name: &str) -> Option<Scope> {", "    match name {"]
    lines += [f"        {rust_string(name)} => return Some(Scope::{scope})," for name, scope in sorted(schema.scopes.items())]
    lines += ["        _ => return None,", "    }", "}", ""]
    return "\n".join(lines)


def formatted(source: str) -> str:
    result = subprocess.run(
        ["rustfmt", "+1.99.1", "--edition", "2024", "--emit", "stdout", "--config", "newline_style=Unix"],
        input=source, text=True, capture_output=True, check=True,
    )
    return result.stdout


def generate(schema_path: Path, output_path: Path, check: bool) -> int:
    source = formatted(render(json.loads(schema_path.read_text(encoding="utf-8"))))
    expected = source.encode("utf-8")
    if check:
        if not output_path.is_file() or output_path.read_bytes() != expected:
            print("generated option accessors are stale; run tools/generate_options.py", file=sys.stderr)
            return 1
    else:
        output_path.write_bytes(expected)
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="compare output without writing any files")
    args = parser.parse_args(argv)
    try:
        return generate(SCHEMA, OUTPUT, args.check)
    except (ValueError, KeyError, TypeError, OSError, subprocess.SubprocessError) as e:
        print(f"option generation failed: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
