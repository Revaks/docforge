#!/usr/bin/env python3
"""Assemble the self-contained Windows payload used by the DocForge MSI.

The installer ships Tesseract (with language data), PDFium, DejaVu Sans,
LibreOffice, a Java runtime, EPUBCheck and a fixed-version WebView2 runtime.
This script downloads the pinned upstream artifacts, extracts them into a cache
and builds a clean staging directory for the WiX build.
"""

from __future__ import annotations

import argparse
import concurrent.futures
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import time
import urllib.error
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PACKAGING = ROOT / "packaging" / "windows"
DEFAULT_CACHE = PACKAGING / "cache"
DEFAULT_STAGE = ROOT / "dist" / "windows" / "stage"
DEFAULT_CLI = ROOT / "rust" / "docforge" / "target" / "release" / "docforge.exe"
DEFAULT_DESKTOP = ROOT / "rust" / "docforge-desktop" / "target" / "release" / "docforge-desktop.exe"
TESSDATA_LOCK = PACKAGING / "tessdata_fast.lock.json"
VCREDIST_DIR = PACKAGING / "vcredist"

TESSERACT_URL = (
    "https://github.com/tesseract-ocr/tesseract/releases/download/5.5.6/"
    "tesseract-ocr-w64-setup-5.5.6.20261219.exe"
)
TESSERACT_SHA256 = "094084a2c183be3b2d834ae5e15a942ebb85695ea164b1364e50d650c931d7e8"
TESSERACT_SPDX_URL = (
    "https://github.com/tesseract-ocr/tesseract/releases/download/5.5.6/"
    "tesseract-ocr-w64-setup-5.5.6.20261219.spdx.json"
)
TESSERACT_SPDX_SHA256 = "a6c07334b7b1c1ace36bf34e449d35eb6425d49f344f92d506df080050ed9bc7"

PDFIUM_URL = (
    "https://github.com/bblanchon/pdfium-binaries/releases/download/chromium/8066/"
    "pdfium-win-x64.tgz"
)
PDFIUM_SHA256 = "739a57d597d864297909cc40a2411eba728490c76a0fa25e3ea299c7f6b07020"
PDFIUM_DLL_SHA256 = "d42c452a4cf8ca19a87e9c659d4e05035be742c21696ac13431cf73ac1bbf14b"

DEJAVU_URL = (
    "https://github.com/dejavu-fonts/dejavu-fonts/releases/download/version_2_37/"
    "dejavu-sans-ttf-2.37.zip"
)
DEJAVU_SHA256 = "5c6e497a2f36552cb5ffb112c413a6af39c0f3c47653662b90b4fa6499822fd7"

EPUBCHECK_URL = (
    "https://github.com/w3c/epubcheck/releases/download/v5.4.0/epubcheck-5.4.0.zip"
)
EPUBCHECK_SHA256 = "33350c61038e71dfb3d45a76aed04bf5481e6d5500cb780f6e98db8bbd15a28c"

JRE_URL = (
    "https://github.com/adoptium/temurin21-binaries/releases/download/"
    "jdk-21.0.13.1%2B2/OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip"
)
JRE_SHA256 = "e15ee1e54a5a3b38027a09cedfa87bc3348d7dd3ce50866dd3d9671d7fffc6c1"

LIBREOFFICE_URLS = [
    "https://ftp.lysator.liu.se/pub/tdf/libreoffice/stable/26.8.4/win/x86_64/"
    "LibreOffice_26.8.4_Win_x86-64.msi",
    "https://ftp.bme.hu/pub/mirrors/tdf/libreoffice/stable/26.8.4/win/x86_64/"
    "LibreOffice_26.8.4_Win_x86-64.msi",
    "https://download.documentfoundation.org/libreoffice/stable/26.8.4/win/x86_64/"
    "LibreOffice_26.8.4_Win_x86-64.msi",
]
LIBREOFFICE_SHA256 = "ee44cbdb322e78eb730ccc4f6a3363443f71918b8ac7970dd3297a44da4588db"

WEBVIEW2_URL = (
    "https://msedge.sf.dl.delivery.mp.microsoft.com/filestreamingservice/files/"
    "bedba21e-005c-4139-81c2-3d01146d4940/"
    "Microsoft.WebView2.FixedVersionRuntime.159.0.4402.78.x64.cab"
)
WEBVIEW2_SHA256 = "d54077f554cd2c9091184320396a4264dc21507c21c5985b487287ab9840682a"
WEBVIEW2_VERSION = "159.0.4402.78"

LESSMSI_URL = (
    "https://github.com/activescott/lessmsi/releases/download/v2.12.15/"
    "lessmsi-v2.12.15.zip"
)
LESSMSI_SHA256 = "4769e9a5ccbf9ae26821f0b8a78c0ced92742501791d1c480403889dc6350e28"

LO_IGNORED_TOP_LEVEL = {
    "help",
    "readmes",
}
LO_IGNORED_SHARE = {
    "share/extensions",
    "share/gallery",
    "share/template",
    "share/autotext",
    "share/basic",
    "share/Scripts",
    "share/wizards",
    "share/autocorr",
    "share/xpdfimport",
}
LO_KEEP_RESOURCES = {"ru", "en_GB", "common"}


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def file_ok(path: Path, expected_sha256: str | None, expected_size: int | None) -> bool:
    if not path.is_file():
        return False
    if expected_size is not None and path.stat().st_size != expected_size:
        return False
    if expected_sha256 is not None and sha256_file(path) != expected_sha256:
        return False
    return True


def download(
    urls: str | list[str],
    filename: str,
    sha256: str,
    size: int | None = None,
    directory: Path | None = None,
) -> Path:
    if isinstance(urls, str):
        urls = [urls]
    directory = directory or (DEFAULT_CACHE / "downloads")
    directory.mkdir(parents=True, exist_ok=True)
    target = directory / filename
    if file_ok(target, sha256, size):
        print(f"cached  {filename} ({target.stat().st_size} bytes)", flush=True)
        return target

    last_error: Exception | None = None
    for url in urls:
        part = target.with_suffix(target.suffix + ".part")
        for attempt in range(1, 6):
            try:
                print(f"fetch   {filename} from {url}", flush=True)
                started = time.time()
                request = urllib.request.Request(url, headers={"User-Agent": "docforge-build/1.0"})
                with urllib.request.urlopen(request, timeout=180) as response, part.open("wb") as handle:
                    while True:
                        chunk = response.read(1024 * 1024)
                        if not chunk:
                            break
                        handle.write(chunk)
                if not file_ok(part, sha256, size):
                    actual = sha256_file(part)
                    raise RuntimeError(f"checksum mismatch for {filename}: {actual} != {sha256}")
                os.replace(part, target)
                print(
                    f"        {target.stat().st_size} bytes in {time.time() - started:.1f}s",
                    flush=True,
                )
                return target
            except Exception as error:  # noqa: BLE001 - try the next mirror or retry
                last_error = error
                print(f"        failed (attempt {attempt}/5): {error}", flush=True)
                try:
                    part.unlink()
                except FileNotFoundError:
                    pass
                retryable = False
                delay = min(60, attempt * 5)
                if isinstance(error, urllib.error.HTTPError):
                    retryable = error.code in (429, 500, 502, 503, 504)
                    retry_after = error.headers.get("Retry-After") if error.headers else None
                    if retry_after and retry_after.strip().isdigit():
                        delay = max(delay, min(120, int(retry_after)))
                elif isinstance(error, urllib.error.URLError):
                    retryable = True
                if retryable and attempt < 5:
                    print(f"        retrying in {delay}s", flush=True)
                    time.sleep(delay)
                    continue
                break
    raise SystemExit(f"could not download {filename}: {last_error}")


def run(command: list[Path | str], cwd: Path | None = None, log_path: Path | None = None) -> None:
    textual = [str(part) for part in command]
    print("run     " + " ".join(textual), flush=True)
    if log_path is not None:
        log_path.parent.mkdir(parents=True, exist_ok=True)
        with log_path.open("wb") as log:
            process = subprocess.run(textual, cwd=cwd, stdout=log, stderr=subprocess.STDOUT)
    else:
        process = subprocess.run(textual, cwd=cwd)
    if process.returncode != 0:
        raise SystemExit(f"command failed with exit code {process.returncode}: {' '.join(textual)}")


def find_7zip(explicit: str | None) -> Path:
    candidates: list[Path] = []
    if explicit:
        candidates.append(Path(explicit))
    if os.environ.get("SEVENZIP"):
        candidates.append(Path(os.environ["SEVENZIP"]))
    for name in ("7z.exe", "7z"):
        found = shutil.which(name)
        if found:
            candidates.append(Path(found))
    candidates.extend(
        [
            Path(r"C:\Program Files\7-Zip\7z.exe"),
            Path(r"C:\Program Files (x86)\7-Zip\7z.exe"),
            DEFAULT_CACHE / "tools" / "7zip-full" / "7z.exe",
        ]
    )
    for candidate in candidates:
        if candidate.is_file():
            return candidate
    raise SystemExit(
        "7-Zip (7z.exe) not found. Install it or pass --sevenzip PATH. "
        "It is used to unpack the Tesseract and WebView2 packages."
    )


def find_lessmsi(explicit: str | None) -> Path:
    candidates: list[Path] = []
    if explicit:
        candidates.append(Path(explicit))
    if os.environ.get("LESSMSI"):
        candidates.append(Path(os.environ["LESSMSI"]))
    for name in ("lessmsi.exe", "lessmsi"):
        found = shutil.which(name)
        if found:
            candidates.append(Path(found))
    lessmsi_dir = DEFAULT_CACHE / "tools" / "lessmsi"
    if lessmsi_dir.is_dir():
        candidates.extend(lessmsi_dir.glob("**/lessmsi.exe"))
    for candidate in candidates:
        if candidate.is_file():
            return candidate

    archive = download([LESSMSI_URL], "lessmsi-v2.12.15.zip", LESSMSI_SHA256)
    target = DEFAULT_CACHE / "tools" / "lessmsi"
    if target.is_dir():
        shutil.rmtree(target)
    target.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive) as bundle:
        bundle.extractall(target)
    for candidate in target.glob("**/lessmsi.exe"):
        return candidate
    raise SystemExit("lessmsi.exe was not found after extracting its release archive")


def extract_zip_stripped(archive_path: Path, target: Path) -> None:
    if target.is_dir():
        shutil.rmtree(target)
    target.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive_path) as archive:
        for info in archive.infolist():
            parts = info.filename.split("/")
            if len(parts) < 2:
                continue
            relative = "/".join(parts[1:])
            if not relative or info.is_dir():
                continue
            destination = target / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(info) as source, destination.open("wb") as sink:
                shutil.copyfileobj(source, sink)


def locate_libreoffice_root(extracted: Path) -> Path | None:
    for source_root in (extracted / "SourceDir", extracted):
        office = source_root / "LibreOffice"
        if (office / "program" / "soffice.com").is_file() and (office / "program" / "soffice.exe").is_file():
            return office
    return None


def prepare_libreoffice(lessmsi: Path, cache: Path) -> Path:
    extracted = cache / "extracted" / "libreoffice"
    if locate_libreoffice_root(extracted):
        print("cached  LibreOffice extraction", flush=True)
        return extracted

    msi = download(LIBREOFFICE_URLS, "LibreOffice_26.8.4_Win_x86-64.msi", LIBREOFFICE_SHA256)
    if extracted.is_dir():
        shutil.rmtree(extracted)
    extracted.mkdir(parents=True, exist_ok=True)
    run(
        [lessmsi, "xo", msi, str(extracted) + "\\"],
        log_path=cache / "extracted" / "libreoffice-extract.log",
    )
    if not locate_libreoffice_root(extracted):
        raise SystemExit("LibreOffice extraction did not produce LibreOffice/program/soffice.com")
    return extracted


def prepare_webview2(sevenzip: Path, cache: Path) -> Path:
    extracted = cache / "extracted" / "webview2"
    if extracted.is_dir():
        for candidate in extracted.glob("**/msedgewebview2.exe"):
            return candidate.parent
    archive = download(WEBVIEW2_URL, "Microsoft.WebView2.FixedVersionRuntime.159.0.4402.78.x64.cab", WEBVIEW2_SHA256)
    if extracted.is_dir():
        shutil.rmtree(extracted)
    extracted.mkdir(parents=True, exist_ok=True)
    run(
        [sevenzip, "x", f"-o{extracted}", "-y", archive],
        log_path=cache / "extracted" / "webview2-extract.log",
    )
    for candidate in extracted.glob("**/msedgewebview2.exe"):
        return candidate.parent
    raise SystemExit("WebView2 extraction did not produce msedgewebview2.exe")


def prepare_tesseract(sevenzip: Path, cache: Path) -> Path:
    extracted = cache / "extracted" / "tesseract"
    if (extracted / "tesseract.exe").is_file():
        print("cached  Tesseract extraction", flush=True)
        return extracted
    installer = download(TESSERACT_URL, "tesseract-ocr-w64-setup-5.5.6.20261219.exe", TESSERACT_SHA256)
    if extracted.is_dir():
        shutil.rmtree(extracted)
    extracted.mkdir(parents=True, exist_ok=True)
    run(
        [sevenzip, "x", f"-o{extracted}", "-y", installer],
        log_path=cache / "extracted" / "tesseract-extract.log",
    )
    if not (extracted / "tesseract.exe").is_file():
        raise SystemExit("Tesseract extraction did not produce tesseract.exe")
    return extracted


def prepare_tessdata(cache: Path, workers: int = 3) -> tuple[Path, dict]:
    lock = json.loads(TESSDATA_LOCK.read_text(encoding="utf-8"))
    target = cache / "downloads" / "tessdata"
    target.mkdir(parents=True, exist_ok=True)
    entries = list(lock["files"]) + [lock["license"], lock["readme"]]
    commit = lock["commit"]
    repository = lock["repository"]

    def fetch(entry: dict):
        url = f"https://raw.githubusercontent.com/{repository}/{commit}/{entry['name']}"
        return download(
            [url],
            entry["name"],
            entry["sha256"],
            entry["size"],
            directory=target,
        )

    started = time.time()
    with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as executor:
        paths = list(executor.map(fetch, entries))
    print(
        f"        tessdata: {len(paths)} files verified in {time.time() - started:.1f}s",
        flush=True,
    )
    return target, lock


def ensure_pdfium(cache: Path) -> Path:
    target = cache / "extracted" / "pdfium"
    if (target / "pdfium.dll").is_file() and (target / "licenses").is_dir():
        return target
    archive_path = download(PDFIUM_URL, "pdfium-win-x64.tgz", PDFIUM_SHA256)
    if target.is_dir():
        shutil.rmtree(target)
    target.mkdir(parents=True, exist_ok=True)
    with tarfile.open(archive_path) as archive:
        for member in archive.getmembers():
            if member.name not in ("bin/pdfium.dll", "LICENSE") and not member.name.startswith(
                "licenses/"
            ):
                continue
            if not member.isfile():
                continue
            destination = target / member.name
            destination.parent.mkdir(parents=True, exist_ok=True)
            if member.name == "bin/pdfium.dll":
                destination = target / "pdfium.dll"
            with archive.extractfile(member) as source, destination.open("wb") as sink:
                shutil.copyfileobj(source, sink)
    if sha256_file(target / "pdfium.dll") != PDFIUM_DLL_SHA256:
        raise SystemExit("PDFium DLL does not match the pinned digest")
    return target


def ensure_dejavu(cache: Path) -> Path:
    target = cache / "extracted" / "dejavu"
    if (target / "DejaVuSans.ttf").is_file():
        return target
    archive_path = download(DEJAVU_URL, "dejavu-sans-ttf-2.37.zip", DEJAVU_SHA256)
    if target.is_dir():
        shutil.rmtree(target)
    target.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive_path) as archive:
        for info in archive.infolist():
            if info.filename.endswith("ttf/DejaVuSans.ttf") or info.filename.endswith("/LICENSE"):
                destination = target / Path(info.filename).name
                with archive.open(info) as source, destination.open("wb") as sink:
                    shutil.copyfileobj(source, sink)
    return target


def ensure_epubcheck(cache: Path) -> Path:
    target = cache / "extracted" / "epubcheck"
    if (target / "epubcheck.jar").is_file():
        return target
    archive_path = download(EPUBCHECK_URL, "epubcheck-5.4.0.zip", EPUBCHECK_SHA256)
    extract_zip_stripped(archive_path, target)
    return target


def ensure_jre(cache: Path) -> Path:
    target = cache / "extracted" / "jre"
    if (target / "bin" / "java.exe").is_file():
        return target
    archive_path = download(JRE_URL, "OpenJDK21U-jre_x64_windows_hotspot_21.0.13.1_2.zip", JRE_SHA256)
    extract_zip_stripped(archive_path, target)
    return target


def copy_tree(source: Path, destination: Path, ignore=None) -> None:
    print(f"copy    {source} -> {destination}", flush=True)
    shutil.copytree(source, destination, ignore=ignore)
    print(f"        copied ({sum(1 for _ in destination.rglob('*'))} entries)", flush=True)


def libreoffice_ignore(source_root: Path):
    def ignore(directory: str, names: list[str]) -> set[str]:
        relative = Path(directory).resolve().relative_to(source_root.resolve()).as_posix()
        ignored: set[str] = set()
        if relative == ".":
            ignored.update(name for name in names if name in LO_IGNORED_TOP_LEVEL)
            ignored.update(name for name in names if name.startswith("test-profile"))
            return ignored
        if relative == "share":
            ignored.update(
                name for name in names if f"share/{name}" in LO_IGNORED_SHARE
            )
        if relative in LO_IGNORED_SHARE:
            return set(names)
        if relative == "share/config":
            ignored.update(
                name for name in names if name.startswith("images_") and name.endswith(".zip")
            )
        if relative == "program":
            ignored.update(
                name
                for name in names
                if name == "python-core" or name.startswith("python-core-") or name == "classes"
            )
        if relative == "program/resource":
            ignored.update(name for name in names if name not in LO_KEEP_RESOURCES)
        return ignored

    return ignore


def copy_licenses(stage: Path, cache: Path, tesseract: Path, pdfium: Path, dejavu: Path, epubcheck: Path, jre: Path, libreoffice_source: Path, tessdata: Path) -> None:
    licenses = stage / "resources" / "licenses"
    licenses.mkdir(parents=True, exist_ok=True)

    def copy(source: Path, name: str) -> None:
        if source.is_file():
            shutil.copy2(source, licenses / name)
        else:
            print(f"warning missing license source: {source}", flush=True)

    copy(tesseract / "doc" / "LICENSE", "tesseract-LICENSE")
    copy(tesseract / "doc" / "AUTHORS", "tesseract-AUTHORS")
    copy(tesseract / "doc" / "README.md", "tesseract-README.md")
    spdx = download(TESSERACT_SPDX_URL, "tesseract-ocr-w64-setup-5.5.6.20261219.spdx.json", TESSERACT_SPDX_SHA256)
    copy(spdx, "tesseract.spdx.json")
    copy(tessdata / "LICENSE", "tessdata_fast-LICENSE")
    copy(tessdata / "README.md", "tessdata_fast-README.md")
    copy(pdfium / "LICENSE", "pdfium-LICENSE")
    if (pdfium / "licenses").is_dir():
        shutil.copytree(pdfium / "licenses", licenses / "pdfium-third-party")
    copy(dejavu / "LICENSE", "dejavu-fonts-LICENSE")
    copy(epubcheck / "LICENSE.txt", "epubcheck-LICENSE.txt")
    copy(epubcheck / "THIRD-PARTY.txt", "epubcheck-THIRD-PARTY.txt")
    copy(libreoffice_source / "LICENSE.html", "libreoffice-LICENSE.html")
    copy(libreoffice_source / "license.txt", "libreoffice-license.txt")
    copy(libreoffice_source / "NOTICE", "libreoffice-NOTICE")
    copy(VCREDIST_DIR / "LICENSE.rtf", "vcredist-LICENSE.rtf")
    if (jre / "legal").is_dir():
        shutil.copytree(jre / "legal", licenses / "jre-legal", dirs_exist_ok=True)
    if (epubcheck / "licenses").is_dir():
        shutil.copytree(epubcheck / "licenses", licenses / "epubcheck-licenses", dirs_exist_ok=True)

    (licenses / "webview2-runtime-NOTICE.txt").write_text(
        "Microsoft Edge WebView2 Runtime, fixed version "
        f"{WEBVIEW2_VERSION}\n"
        "Copyright (c) Microsoft Corporation. All rights reserved.\n\n"
        "The runtime is redistributed under the Microsoft Edge WebView2 Runtime "
        "license terms. See https://learn.microsoft.com/microsoft-edge/webview2/ for "
        "the current terms. Additional third-party notices can be opened with "
        "show_third_party_software_licenses.bat in the WebView2 runtime directory.\n",
        encoding="utf-8",
    )


def copy_vcredist(target: Path) -> None:
    target.mkdir(parents=True, exist_ok=True)
    for dll in sorted(VCREDIST_DIR.glob("*.dll")):
        shutil.copy2(dll, target / dll.name)


def stage_payload(args: argparse.Namespace) -> None:
    if os.name != "nt":
        raise SystemExit("The Windows payload can only be assembled on Windows")

    cache = Path(args.cache).resolve()
    stage = Path(args.stage).resolve()
    cli = Path(args.cli).resolve()
    desktop = Path(args.desktop).resolve()
    sevenzip = find_7zip(args.sevenzip)
    lessmsi = find_lessmsi(args.lessmsi)
    print(f"cache   {cache}", flush=True)
    print(f"stage   {stage}", flush=True)
    print(f"7-Zip   {sevenzip}", flush=True)
    print(f"lessmsi {lessmsi}", flush=True)

    if not cli.is_file():
        raise SystemExit(f"CLI binary not found: {cli} (build rust/docforge first)")
    if not desktop.is_file():
        raise SystemExit(f"desktop binary not found: {desktop} (build rust/docforge-desktop first)")
    if not (ROOT / "THIRD_PARTY_NOTICES.md").is_file():
        raise SystemExit("THIRD_PARTY_NOTICES.md is missing from the repository root")

    tesseract = prepare_tesseract(sevenzip, cache)
    tessdata, lock = prepare_tessdata(cache)
    pdfium = ensure_pdfium(cache)
    dejavu = ensure_dejavu(cache)
    epubcheck = ensure_epubcheck(cache)
    jre = ensure_jre(cache)
    libreoffice_extracted = prepare_libreoffice(lessmsi, cache)
    libreoffice_source = locate_libreoffice_root(libreoffice_extracted)
    if libreoffice_source is None:
        raise SystemExit("LibreOffice was not found in the extraction cache")
    webview2 = prepare_webview2(sevenzip, cache)

    if stage.is_dir():
        print(f"remove  previous stage {stage}", flush=True)
        shutil.rmtree(stage)
    stage.mkdir(parents=True)
    (stage / "bin").mkdir()
    resources = stage / "resources"
    resources.mkdir()

    shutil.copy2(desktop, stage / "DocForge.exe")
    shutil.copy2(cli, stage / "bin" / "docforge.exe")
    shutil.copy2(ROOT / "README.md", stage / "README.md")
    shutil.copy2(ROOT / "THIRD_PARTY_NOTICES.md", stage / "THIRD_PARTY_NOTICES.md")

    # App-local VC runtime for DocForge, the CLI, Tesseract and LibreOffice.
    copy_vcredist(stage)
    copy_vcredist(stage / "bin")

    def tesseract_ignore(directory: str, names: list[str]) -> set[str]:
        root = tesseract.resolve()
        if Path(directory).resolve() == root:
            return {"tesseract-uninstall.exe", "$PLUGINSDIR"}
        return set()

    copy_tree(tesseract, resources / "tesseract", ignore=tesseract_ignore)
    copy_vcredist(resources / "tesseract")
    tessdata_target = resources / "tesseract" / "tessdata"
    tessdata_target.mkdir(parents=True, exist_ok=True)
    for entry in lock["files"]:
        shutil.copy2(tessdata / entry["name"], tessdata_target / entry["name"])

    (resources / "pdfium").mkdir()
    shutil.copy2(pdfium / "pdfium.dll", resources / "pdfium" / "pdfium.dll")
    (resources / "fonts").mkdir()
    shutil.copy2(dejavu / "DejaVuSans.ttf", resources / "fonts" / "DejaVuSans.ttf")
    copy_tree(epubcheck, resources / "epubcheck")
    copy_tree(jre, resources / "jre")
    copy_tree(webview2, resources / "webview2")

    libreoffice_target = resources / "libreoffice"
    copy_tree(libreoffice_source, libreoffice_target, ignore=libreoffice_ignore(libreoffice_source))
    source_dir = libreoffice_source.parent
    fonts = source_dir / "Fonts"
    if fonts.is_dir():
        copy_tree(fonts, libreoffice_target / "Fonts")
    copy_vcredist(libreoffice_target / "program")

    copy_licenses(
        stage,
        cache,
        tesseract,
        pdfium,
        dejavu,
        epubcheck,
        jre,
        libreoffice_source,
        tessdata,
    )

    required = {
        stage / "DocForge.exe",
        stage / "bin" / "docforge.exe",
        resources / "tesseract" / "tesseract.exe",
        resources / "tesseract" / "tessdata" / "rus.traineddata",
        resources / "tesseract" / "tessdata" / "eng.traineddata",
        resources / "tesseract" / "tessdata" / "osd.traineddata",
        resources / "pdfium" / "pdfium.dll",
        resources / "fonts" / "DejaVuSans.ttf",
        resources / "libreoffice" / "program" / "soffice.com",
        resources / "libreoffice" / "program" / "soffice.exe",
        resources / "libreoffice" / "program" / "mergedlo.dll",
        resources / "libreoffice" / "share" / "registry",
        resources / "jre" / "bin" / "java.exe",
        resources / "epubcheck" / "epubcheck.jar",
        resources / "webview2" / "msedgewebview2.exe",
    }
    missing = sorted(str(path) for path in required if not path.exists())
    if missing:
        raise SystemExit("payload is incomplete; missing:\n  " + "\n  ".join(missing))

    trained = list((resources / "tesseract" / "tessdata").glob("*.traineddata"))
    if len(trained) < len(lock["files"]):
        raise SystemExit(
            f"expected {len(lock['files'])} traineddata files, found {len(trained)}"
        )

    files = [path for path in stage.rglob("*") if path.is_file()]
    size = sum(path.stat().st_size for path in files)
    print(
        f"payload ready: {len(files)} files, {size / (1024 ** 3):.2f} GiB ({stage})",
        flush=True,
    )


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", default=str(DEFAULT_STAGE), help="output staging directory")
    parser.add_argument("--cli", default=str(DEFAULT_CLI), help="release docforge.exe")
    parser.add_argument("--desktop", default=str(DEFAULT_DESKTOP), help="release docforge-desktop.exe")
    parser.add_argument("--cache", default=str(DEFAULT_CACHE), help="download/extraction cache")
    parser.add_argument("--sevenzip", default=None, help="path to 7z.exe")
    parser.add_argument("--lessmsi", default=None, help="path to lessmsi.exe")
    args = parser.parse_args()
    stage_payload(args)


if __name__ == "__main__":
    main()
