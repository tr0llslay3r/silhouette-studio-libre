#!/bin/sh
# Refresh translations/*.ts from the source (new texts appear there
# untranslated, removed ones are dropped), then compile them to the .qm
# files the app loads. Needs Qt 6's lupdate/lrelease (Arch: qt6-tools).
set -eu
cd "$(dirname "$0")/.."
LUPDATE=$(command -v lupdate6 || command -v lupdate)
LRELEASE=$(command -v lrelease6 || command -v lrelease)
for ts in translations/*.ts; do
  "$LUPDATE" -silent -no-obsolete -locations none -extensions py silhouette_studio_libre -ts "$ts"
  name=$(basename "$ts" .ts)
  "$LRELEASE" -silent "$ts" -qm "silhouette_studio_libre/resources/translations/$name.qm"
done
