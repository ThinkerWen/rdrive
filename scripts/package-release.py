#!/usr/bin/env python3

import argparse
import os
import shutil
import stat
import tarfile
import tempfile
import zipfile
from pathlib import Path


BINARIES = ("rdrive", "rdrive-worker", "rdrive-migrate", "rdrive-admin")
RELEASE_LABEL_CHARACTERS = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ._-"
PLATFORMS = {
    "linux-amd64": "tar.gz",
    "mac-arm64": "tar.gz",
    "windows-x64": "zip",
}


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Package RDrive binaries, web assets, and deployment files."
    )
    parser.add_argument("--platform", choices=PLATFORMS, required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--web-dir", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, default=Path("dist"))
    return parser.parse_args()


def copy_file(source: Path, destination: Path, executable: bool = False) -> None:
    if not source.is_file():
        raise SystemExit(f"Required file does not exist: {source}")
    destination.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, destination)
    if executable and os.name != "nt":
        destination.chmod(destination.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def create_zip(source: Path, archive_name: str, output: Path) -> None:
    with zipfile.ZipFile(output, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for path in sorted(source.rglob("*")):
            archive.write(path, Path(archive_name) / path.relative_to(source))


def create_tar(source: Path, archive_name: str, output: Path) -> None:
    with tarfile.open(output, "w:gz") as archive:
        archive.add(source, arcname=archive_name)


def main() -> None:
    args = parse_args()
    version = args.version.strip()
    if not version or any(
        character not in RELEASE_LABEL_CHARACTERS for character in version
    ):
        raise SystemExit(f"Unsupported release label: {version!r}")
    if not (args.web_dir / "index.html").is_file():
        raise SystemExit(f"Web build is incomplete: {args.web_dir}")

    repository = Path(__file__).resolve().parents[1]
    archive_name = f"rdrive-{version}-{args.platform}"
    extension = PLATFORMS[args.platform]
    args.output_dir.mkdir(parents=True, exist_ok=True)
    output = args.output_dir / f"{archive_name}.{extension}"
    output.unlink(missing_ok=True)
    executable_suffix = ".exe" if args.platform == "windows-x64" else ""

    with tempfile.TemporaryDirectory(prefix="rdrive-release-") as temporary:
        staging = Path(temporary) / archive_name
        staging.mkdir()

        for binary in BINARIES:
            copy_file(
                args.bin_dir / f"{binary}{executable_suffix}",
                staging / f"{binary}{executable_suffix}",
                executable=True,
            )
        copy_file(repository / "README.md", staging / "README.md")
        copy_file(repository / "README_zh.md", staging / "README_zh.md")
        copy_file(repository / "LICENSE", staging / "LICENSE")
        copy_file(repository / ".env.example", staging / ".env.example")
        shutil.copytree(args.web_dir, staging / "web" / "dist")

        if extension == "zip":
            create_zip(staging, archive_name, output)
        else:
            create_tar(staging, archive_name, output)

    print(output)


if __name__ == "__main__":
    main()
