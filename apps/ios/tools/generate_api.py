#!/usr/bin/env python3
"""Writes the app's API types from the server's own description of its API.

    generate_api.py            write Package/Sources/Core/API.generated.swift
    generate_api.py --check    fail when that file isn't what this would write

`docs/api/v2.openapi.json` describes every operation; `api.json` names the few
the app uses, with the fields it sends and reads. Anything else the server
says is ignored, so it can add to an answer without the app noticing. Taking
away or renaming something the app uses fails here, in the server's own
checks, rather than on somebody's phone.

A value from a fixed list (a status group, a kind) is read as plain text: a
new one must not stop an old app from reading the rest.
"""

import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
SPEC = HERE.parents[2] / "docs/api/v2.openapi.json"
OUT = HERE.parent / "Package/Sources/Core/API.generated.swift"
SCALARS = {"string": "String", "integer": "Int", "number": "Double", "boolean": "Bool"}


class Gone(Exception):
    """Something the app uses isn't in the API any more."""


class Generator:
    def __init__(self, spec: dict, wanted: dict) -> None:
        self.schemas = spec["components"]["schemas"]
        self.paths = {path.rsplit("/", 1)[-1]: item["post"] for path, item in spec["paths"].items() if "/ops/" in path}
        self.wanted = wanted
        self.used: set[str] = set()

    def text(self) -> str:
        blocks = [self.operation(name, use) for name, use in sorted(self.wanted["operations"].items())]
        types = [self.named(name, fields) for name, fields in sorted(self.wanted["types"].items())]
        unused = sorted(set(self.wanted["types"]) - self.used)
        if unused:
            raise Gone(f"api.json lists types no operation uses: {', '.join(unused)}")
        head = "// Written by tools/generate_api.py from docs/api/v2.openapi.json. Don't edit:\n// change tools/api.json and run it again.\n"
        return "\n".join([head, *blocks, *types])

    def operation(self, name: str, use: dict) -> str:
        if name not in self.paths:
            raise Gone(f"the operation {name}")
        post = self.paths[name]
        sent = self.fields(post["requestBody"]["content"]["application/json"]["schema"], use["send"], name)
        answers = post["responses"]["200"]["content"]["application/json"]["schema"]["oneOf"]
        read = self.fields(answers[0]["properties"]["value"], use["read"], name)
        writes = any(p["name"] == "Idempotency-Key" for p in post.get("parameters", []))
        lines = [
            f"public struct {camel(name)}: Operation {{",
            f'    public static let name = "{name}"',
            f"    public static let writes = {str(writes).lower()}",
            *properties(sent),
            *initializer(sent),
            "    public struct Answer: Codable, Hashable, Sendable {",
            *("    " + line for line in properties(read)),
            "    }",
            "}",
            "",
        ]
        return "\n".join(lines)

    def named(self, name: str, wanted: list[str]) -> str:
        if name not in self.schemas:
            raise Gone(f"the type {name}")
        fields = self.fields(self.schemas[name], wanted, name)
        plain = [f for f in fields if f == ("id", "String", True)]
        kinds = "Codable, Hashable, Sendable" + (", Identifiable" if plain else "")
        return "\n".join([f"public struct {name}: {kinds} {{", *properties(fields), *initializer(fields), "}", ""])

    def fields(self, schema: dict, wanted: list[str], where: str) -> list[tuple[str, str, bool]]:
        schema = self.resolved(schema)
        # One of several shapes: a field is sure to be there only when every shape has it.
        shapes = schema.get("oneOf", [schema])
        fields = []
        for name in wanted:
            having = [s for s in shapes if name in s.get("properties", {})]
            if not having:
                raise Gone(f"{where}.{name}")
            kind, null = self.type(having[0]["properties"][name], f"{where}.{name}")
            sure = len(having) == len(shapes) and all(name in s.get("required", []) for s in shapes)
            fields.append((name, kind, sure and not null))
        return fields

    def resolved(self, schema: dict) -> dict:
        while "$ref" in schema:
            schema = self.schemas[schema["$ref"].rsplit("/", 1)[-1]]
        return schema

    def type(self, schema: dict, where: str) -> tuple[str, bool]:
        """Its Swift type, and whether it can be null."""
        if "anyOf" in schema:
            real = [s for s in schema["anyOf"] if s.get("type") != "null"]
            if len(real) == 1:
                return self.type(real[0], where)[0], len(real) < len(schema["anyOf"])
        if "$ref" in schema:
            name = schema["$ref"].rsplit("/", 1)[-1]
            if self.is_text(self.schemas[name]):
                return "String", False
            if name not in self.wanted["types"]:
                raise Gone(f"{where} is a {name}, which api.json doesn't list")
            self.used.add(name)
            return name, False
        if self.is_text(schema):
            return "String", False
        kinds = schema.get("type")
        kinds = [kinds] if isinstance(kinds, str) else list(kinds or [])
        null = "null" in kinds
        kinds = [k for k in kinds if k != "null"]
        if kinds == ["array"]:
            return f"[{self.type(schema['items'], where)[0]}]", null
        if len(kinds) == 1 and kinds[0] in SCALARS:
            return SCALARS[kinds[0]], null
        raise Gone(f"{where} has a shape this can't write: {json.dumps(schema)[:200]}")

    def is_text(self, schema: dict) -> bool:
        schema = self.resolved(schema)
        if isinstance(schema.get("const"), str) or "enum" in schema:
            return True
        return "oneOf" in schema and all(self.is_text(s) for s in schema["oneOf"])


def camel(name: str) -> str:
    return "".join(part.capitalize() for part in name.split("_"))


def properties(fields: list[tuple[str, str, bool]]) -> list[str]:
    return [f"    public var {name}: {kind}{'' if sure else '?'}" for name, kind, sure in fields]


def initializer(fields: list[tuple[str, str, bool]]) -> list[str]:
    takes = ", ".join(f"{name}: {kind}{'' if sure else '? = nil'}" for name, kind, sure in fields)
    return [f"    public init({takes}) {{", *(f"        self.{name} = {name}" for name, _, _ in fields), "    }"]


def main() -> int:
    spec = json.loads(SPEC.read_text())
    wanted = json.loads((HERE / "api.json").read_text())
    try:
        text = Generator(spec, wanted).text()
    except Gone as gone:
        print(f"The iPhone and iPad app uses something the API no longer has: {gone}", file=sys.stderr)
        print("Keep it, or change what the app uses (apps/ios/README.md, \"When the API changes\").", file=sys.stderr)
        return 1
    if "--check" in sys.argv[1:]:
        if not OUT.exists() or OUT.read_text() != text:
            print(f"{OUT.name} is out of date: run apps/ios/tools/generate_api.py", file=sys.stderr)
            return 1
        return 0
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
