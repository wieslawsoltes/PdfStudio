#!/usr/bin/env python3
"""Generate the complete eSignature v2.1 route/schema catalog from the official spec.

Usage: python scripts/generate-docusign-api.py /path/to/esignature.rest.swagger-v2.1.json
The pinned digest prevents silently generating a different API contract.
"""

import hashlib
import json
import pathlib
import sys

COMMIT = "858a3ae59b0edbc8beea4fa3a6d7fe803833dd68"
SOURCE = f"https://github.com/docusign/OpenAPI-Specifications/blob/{COMMIT}/esignature.rest.swagger-v2.1.json"
SHA256 = "77f1998c313d69701eca52cb80e860c2a4b7e97bdceea11fd0427f9405f06c2e"
ROOT = pathlib.Path(__file__).resolve().parents[1]
METHODS = {"get", "post", "put", "patch", "delete", "head", "options"}


def schema(value):
    """Keep validation/serialization structure; omit prose and vendor documentation."""
    if isinstance(value, list):
        return [schema(item) for item in value]
    if not isinstance(value, dict):
        return value
    return {
        key: schema(item)
        for key, item in value.items()
        if key not in {"description", "summary", "example", "examples", "externalDocs"}
        and not key.startswith("x-")
    }


def generate(path):
    raw = path.read_bytes()
    if hashlib.sha256(raw).hexdigest() != SHA256:
        raise ValueError("The input does not match the pinned official specification")
    spec = json.loads(raw)
    operations = {}
    for route, methods in sorted(spec["paths"].items()):
        for method, operation in sorted(methods.items()):
            if method not in METHODS:
                continue
            operation_id = operation["operationId"]
            if operation_id in operations:
                raise ValueError(f"Duplicate operationId: {operation_id}")
            operations[operation_id] = {
                "method": method.upper(),
                "path": route,
                "tags": operation.get("tags", []),
                "parameters": schema(methods.get("parameters", []) + operation.get("parameters", [])),
                "consumes": operation.get("consumes", spec.get("consumes", [])),
                "produces": operation.get("produces", spec.get("produces", [])),
                "responses": schema(operation.get("responses", {})),
            }
    catalog = {
        "source": SOURCE,
        "commit": COMMIT,
        "sha256": hashlib.sha256(raw).hexdigest(),
        "version": spec["info"]["version"],
        "basePath": spec["basePath"],
        "operationCount": len(operations),
        "operations": dict(sorted(operations.items())),
        "schemas": schema(spec["definitions"]),
    }
    target = ROOT / "crates/pdf-studio-docusign/api/esignature-v2.1.json"
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(json.dumps(catalog, sort_keys=False, separators=(",", ":")) + "\n")
    print(f"Generated {len(operations)} operations, {len(catalog['schemas'])} schemas; SHA-256 {catalog['sha256']}")


if __name__ == "__main__":
    generate(pathlib.Path(sys.argv[1]))
