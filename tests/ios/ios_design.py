"""Check the editable iPhone components and their Settings contract against the Web design."""
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def nodes(node):
    yield node
    for child in node.get("children", []):
        yield from nodes(child)
    for override in node.get("descendants", {}).values():
        if "type" in override:
            yield from nodes(override)


def settings_sections(platform):
    document = json.loads((ROOT / f"designs/{platform}.pen").read_text())
    boards = [b for top in document["children"] for b in (top["children"] if top.get("type") == "page" else [top])]
    visible = [board for board in boards if board.get("enabled", True)]
    definitions = [n for board in visible for n in nodes(board) if n.get("reusable")]
    section, = (n for n in definitions if n["name"] == "Settings / Section")
    heading, = (n["id"] for n in section["children"] if n["type"] == "text")
    slot, = (n["id"] for n in section["children"] if "slot" in n)
    titles = set()
    for board in visible:
        if platform == "mobile" and board["name"].startswith("I.") and not board["name"].startswith("I.00"):
            assert not any(n.get("reusable") for n in nodes(board)), f"Move component definitions out of {board['name']}"
        for n in nodes(board):
            if n.get("ref") == section["id"]:
                overrides = n["descendants"]
                assert overrides[slot].get("children"), f"Empty section slot on {board['name']}"
                titles.add(overrides[heading]["content"])
    return titles


if __name__ == "__main__":
    web, ios = settings_sections("web"), settings_sections("mobile")
    assert ios == web and len(ios) == 10, f"Settings mismatch: Web {sorted(web)}; iPhone {sorted(ios)}"
    print("Pencil: native screen instances and all ten Settings sections match the Web contract.")
