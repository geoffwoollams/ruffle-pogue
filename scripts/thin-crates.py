"""Leaves out of crates that cargo vendor wrote what isn't built here. usage: thin-crates.py FOLDER LIST, or --sources CARGO.LOCK
LIST is cargo tree's, of what is used
A crate that isn't in LIST keeps its Cargo.toml and its licences, with an empty library; and all lose their built programs, tests, examples and documents."""
import json, pathlib, re, sys

if sys.argv[1] == "--sources":
    # Cargo's settings, by which it finds all that a Cargo.lock names in FOLDER
    print('[source.upstream]\ndirectory = "FOLDER"\n\n[source.crates-io]\nreplace-with = "upstream"')
    for url, rev in sorted(set(re.findall(r'"git\+([^?"]+)\?rev=([^#"]+)#', open(sys.argv[2]).read()))):
        print(f'\n[source."{url}"]\ngit = "{url}"\nrev = "{rev}"\nreplace-with = "upstream"')
    sys.exit()

folder, used = pathlib.Path(sys.argv[1]), set()
for line in open(sys.argv[2]):
    if found := re.match(r"(\S+) v(\S+)", line):
        used.add(f"{found[1]}-{found[2]}")
BUILT = {".a", ".lib", ".dll", ".exe", ".so", ".dylib", ".o", ".obj", ".rlib", ".wasm", ".jar"}
NOT_BUILT = {"tests", "test", "benches", "examples", "fuzz", "docs", ".github", "corpus", "testdata", "test_data", "viz"}
NOTES = re.compile(r"(?!README)[A-Z_-]+\.md")  # what those who write a crate have for each other
for crate in sorted(folder.iterdir()):
    keep_all = crate.name in used
    manifest = (crate / "Cargo.toml").read_text()
    left = 0
    # what its source takes in from elsewhere in it
    taken = {name.rsplit("/", 1)[-1] for each in crate.rglob("*.rs") for name in re.findall(r'include(?:_str|_bytes)?!\(\s*"([^"]+)"', each.read_text(errors="replace"))} if keep_all else set()
    for path in sorted(crate.rglob("*"), reverse=True):
        inside = path.relative_to(crate)
        if path.is_dir() and not path.is_symlink():
            if not any(path.iterdir()):
                path.rmdir()
            continue
        licence = re.match(r"(?i)(licen[cs]e|copying|copyright|notice|unlicense)", path.name)
        keep = inside.name in ("Cargo.toml", ".cargo-checksum.json") or licence or keep_all and path.suffix not in BUILT and (inside.parts[0] not in NOT_BUILT or path.name in taken and inside.parts[0] == "examples") and (path.name in taken or not NOTES.fullmatch(path.name))
        if not keep:
            path.unlink()
            left += 1
    if not keep_all:
        # what the manifest names has to be there, though nothing reads it
        for name in set(re.findall(r'^path = "(.+\.rs)"', manifest, re.M)) | set(re.findall(r'^build = "(.+)"', manifest, re.M)) | {"src/lib.rs"}:
            file = crate / name
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text("")
    sums = crate / ".cargo-checksum.json"
    whole = json.loads(sums.read_text())
    whole["files"] = {}
    sums.write_text(json.dumps(whole))
    for _ in range(left):
        print(crate.name)
