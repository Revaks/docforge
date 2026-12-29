# DocForge — third-party notices

DocForge itself is distributed under the MIT OR Apache-2.0 license, as declared in
the `license` fields of its Cargo manifests. The Windows installer bundles the
following independent components so that the application works without separate
downloads or system-wide installations.

The original license texts and notices are installed under
`resources\licenses\` and in the component directories. Where a component ships
additional third-party code, its own notice files are included as described
below. This file is an overview; the license texts control.

## OCR

| Component | Version | License | Notice location |
| --- | --- | --- | --- |
| Tesseract OCR | 5.5.6.20261219, Windows x64 build | Apache-2.0; accompanying libraries include Leptonica and other third-party components | `resources\licenses\tesseract-LICENSE`, `resources\licenses\tesseract-AUTHORS`, `resources\licenses\tesseract.spdx.json` |
| tessdata_fast language models | commit `87416418657359cb625c412a48b6e1d6d41c29bd`, all 126 root language models including `osd` | Apache-2.0 | `resources\licenses\tessdata_fast-LICENSE` |

Tesseract and its dependencies are distributed by the Tesseract OCR project.
The SPDX document included with the release lists the individual packages and
their licenses.

## PDF and document tooling

| Component | Version | License | Notice location |
| --- | --- | --- | --- |
| PDFium | Chromium 8066 Windows x64 build from `bblanchon/pdfium-binaries` | BSD-3-Clause and third-party licenses | `resources\licenses\pdfium-LICENSE`, `resources\licenses\pdfium-third-party\` |
| DejaVu Sans font | 2.37 | Bitstream Vera / Arev license (DejaVu license) | `resources\licenses\dejavu-fonts-LICENSE` |
| LibreOffice | 26.8.4.1, Windows x64 | Mozilla Public License 2.0; additional third-party licenses are listed in its license file | `resources\licenses\libreoffice-LICENSE.html`, `resources\licenses\libreoffice-license.txt`, `resources\licenses\libreoffice-NOTICE` |
| EPUBCheck | 5.4.0 | BSD-3-Clause and third-party licenses | `resources\licenses\epubcheck-LICENSE.txt`, `resources\licenses\epubcheck-THIRD-PARTY.txt`, `resources\licenses\epubcheck-licenses\` |
| Eclipse Temurin JRE | 21.0.13.1+2 | GPL-2.0 with Classpath Exception and additional notices | `resources\jre\legal\` and `resources\licenses\jre-legal\` |

LibreOffice is used headlessly for DOCX to PDF conversion and rendering. Its
help files, dictionaries and some optional modules are omitted from the bundled
build; the license and notice files are retained.

## Windows runtime components

| Component | Version | License | Notice location |
| --- | --- | --- | --- |
| Microsoft Edge WebView2 Runtime, fixed version | 159.0.4402.78, x64 | Microsoft Edge WebView2 Runtime license terms | `resources\licenses\webview2-runtime-NOTICE.txt`; the runtime also includes `show_third_party_software_licenses.bat` |
| Microsoft Visual C++ Runtime DLLs | 14.44.35211.0, x64 | Microsoft Visual Studio redistribution terms | `resources\licenses\vcredist-LICENSE.rtf` |

The WebView2 runtime is used as an embedded browser for the DocForge desktop
window. It is fixed to the listed version and is not updated independently of
DocForge.

## Rust application stack

The desktop shell is built with Tauri 2.12.7 and the Rust standard library.
Tauri and the Rust crates used by DocForge are distributed under MIT and/or
Apache-2.0 licenses. Their source and license information are available from
the respective crates and from the Tauri project.

## Build tools (not redistributed)

The release build uses 7-Zip, lessmsi and WiX Toolset to assemble the
installer. These tools are used only at build time and are not installed with
DocForge.

## Notes

This notice does not alter the terms of any component license. If a component's
license text conflicts with this summary, the component's license text prevails.
