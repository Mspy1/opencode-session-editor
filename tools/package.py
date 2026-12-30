"""Build and verify a portable archive without collecting local databases."""
from hashlib import sha256
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import tomllib
from zipfile import ZipFile, ZIP_DEFLATED


def main():
    root = Path(__file__).resolve().parents[1]
    version = tomllib.loads((root / "Cargo.toml").read_text("utf-8"))["package"]["version"]
    cargo = shutil.which("cargo") or Path.home() / ".cargo/bin/cargo.exe"
    subprocess.run([cargo, "build", "--release", "--locked"], cwd=root, check=True)
    directory = root / "dist" / f"opencode-editor-portable-{version}"
    directory.mkdir(exist_ok=True, parents=True)
    # Explicit allowlist: never recurse into a directory with user files.
    files = (root / "target/release/opencode-editor.exe", root / "README.md")
    final = directory.parent / f"{directory.name}.zip"
    with TemporaryDirectory(dir=directory.parent) as staging:
        archive = Path(staging) / final.name
        with ZipFile(archive, "w", compression=ZIP_DEFLATED) as package:
            for source in files:
                package.write(source, f"{directory.name}/{source.name}")
        with ZipFile(archive) as package:
            if len(package.namelist()) != len(files):
                raise ValueError("Unexpected archive contents")
            for source in files:
                expected = sha256(source.read_bytes()).digest()
                if sha256(package.read(f"{directory.name}/{source.name}")).digest() != expected:
                    raise ValueError(f"Archive mismatch: {source.name}")
                dest = directory / source.name
                tmp = Path(staging) / source.name
                shutil.copyfile(source, tmp)
                if sha256(tmp.read_bytes()).digest() != expected:
                    raise ValueError(f"Copy mismatch: {source.name}")
                tmp.replace(dest)
        archive.replace(final)
    print(final)
    print("SHA256:", sha256(final.read_bytes()).hexdigest())


if __name__ == "__main__":
    main()
