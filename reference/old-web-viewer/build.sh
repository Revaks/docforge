#!/bin/sh
set -eu
cd "$(dirname "$0")"
../../node_modules/.bin/esbuild main.tsx --bundle --format=esm --jsx=automatic --minify --outfile=dist/viewer.js
cp viewer.css dist/
cp ../../node_modules/pdfjs-dist/build/pdf.worker.min.mjs dist/
cp dist/*.woff2 dist/*.mjs dist/*.pdf ../../public/
