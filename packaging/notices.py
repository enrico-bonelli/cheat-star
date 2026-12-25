"""List Linux Cargo dependencies, including build tools, and share repeated texts."""
import json
import sys
from pathlib import Path

packages = json.load(sys.stdin)["packages"]
texts = {}
apache = None
missing = []
print("Cargo dependencies (Linux x86_64) and bundled font licenses\n")
for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
    if package["source"] is None:
        continue
    root = Path(package["manifest_path"]).parent
    name = package["name"]
    print(name, package["version"], "—", package["license"])
    print(package["repository"] or f"https://crates.io/crates/{name}")
    files = [p for p in root.iterdir()
             if p.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYRIGHT"))]
    files.extend((root / "LICENSES").glob("*"))
    if package["license_file"]:
        files.append(root / package["license_file"])
    if name == "lua-src":
        # The crate's own MIT license covers the build helper. Include PUC Lua too.
        header, = root.glob("lua-5.3.*/lua.h")
        text = header.read_text()
        start = text.index("* Copyright (C) 1994-")
        end = text.index("****", start)
        notice = text[start:end].replace("* ", "").replace("*\n", "\n").strip()
        assert "Permission is hereby granted" in notice and "DEALINGS IN THE SOFTWARE" in notice
        print("Lua 5.3", "text", texts.setdefault(notice, len(texts) + 1))
    if name == "epaint_default_fonts":
        files.extend((root / "fonts").glob("*.txt"))
    if name == "mlua-sys" and not files:
        # The FFI crate is published from the mlua workspace without its root LICENSE.
        parent = next(p for p in packages if p["name"] == "mlua")
        assert package["repository"] == parent["repository"] and package["license"] == parent["license"] == "MIT"
        root = Path(parent["manifest_path"]).parent
        files.append(root / "LICENSE")
    if name == "iced-x86" and not files:
        # Published from the iced monorepo without a root LICENSE file; extract SPDX + copyright from src/lib.rs.
        assert package["license"] == "MIT"
        header = (root / "src/lib.rs").read_text().splitlines()[:2]
        assert header[0] == "// SPDX-License-Identifier: MIT" and header[1].startswith("// Copyright ")
        mit_body = (Path(__file__).resolve().parent.parent / "LICENSE").read_text()
        mit_body = mit_body[mit_body.index("Permission is hereby granted"):].strip()
        notice = f"MIT License\n\n{header[1].removeprefix('// ')}\n\n{mit_body}"
        print(f"  [{texts.setdefault(notice, len(texts) + 1)}] src/lib.rs (SPDX-License-Identifier: MIT)")
        print()
        continue
    if not any(p.is_file() and p.parent == root for p in files):
        if "Apache-2.0" not in package["license"]:
            raise SystemExit(f"Review missing license for {name}")
        missing.append(name)
    for path in sorted(set(files)):
        if not path.is_file():
            continue
        text = path.read_text().strip()
        number = texts.setdefault(text, len(texts) + 1)
        if path.name == "LICENSE-APACHE" and "Apache License" in text:
            apache = number
        print(f"  [{number}] {path.relative_to(root)}")
    print()
if missing:
    if apache is None:
        raise SystemExit("Missing Apache license text")
    print(f"Apache-2.0 [{apache}] also applies to:", ", ".join(missing))
for text, number in texts.items():
    print(f"\n========== [{number}] ==========\n{text}")
