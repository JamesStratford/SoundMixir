from pathlib import Path
import re
import tomllib
import unittest

ROOT = Path(__file__).parents[1]
NOTICES = ROOT / "THIRD_PARTY_NOTICES.txt"
REGENERATE = ("Dependencies changed; regenerate the notices with `cargo about generate --workspace "
              "--fail -c legal/about.toml legal/notices.hbs -o THIRD_PARTY_NOTICES.txt`")
COMPONENT = re.compile(r"^(\S+) (\d\S*): .+$")


def listed_components():
    lines = NOTICES.read_text(encoding="utf-8").splitlines()
    start = lines.index("Components") + 2
    end = lines.index("Licence texts")
    return {match.groups() for match in map(COMPONENT.match, lines[start:end]) if match}


def locked_packages():
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    return {(package["name"], package["version"]) for package in lock["package"]}


def direct_runtime_dependencies():
    """Registry crates named in [dependencies] of every workspace manifest."""
    manifests = [ROOT / "Cargo.toml", *sorted((ROOT / "crates").glob("*/Cargo.toml"))]
    names = set()
    for manifest in manifests:
        dependencies = tomllib.loads(manifest.read_text(encoding="utf-8")).get("dependencies", {})
        names |= {name for name, spec in dependencies.items()
                  if not (isinstance(spec, dict) and "path" in spec)}
    return names


class NoticesTests(unittest.TestCase):
    def test_every_listed_component_is_still_locked(self):
        stale = sorted(listed_components() - locked_packages())
        self.assertEqual(stale, [], REGENERATE)

    def test_every_direct_dependency_is_listed(self):
        listed_names = {name for name, _ in listed_components()}
        missing = sorted(direct_runtime_dependencies() - listed_names)
        self.assertEqual(missing, [], REGENERATE)


if __name__ == "__main__":
    unittest.main()
