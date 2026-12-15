#!/bin/sh
# The yaml-*.yaml / yaml-*.yaml.json pairs in tests/fixtures are handwritten:
# YAML 1.2.2 spec examples the subset reads (chapter 2, and 5.13, 6.1, 7.x,
# 8.x; 2.27 without its local tag), a docker-compose file, a GitHub Actions
# workflow, a Kubernetes Deployment, a JSON document and edge cases. No YAML
# library is the oracle: PyYAML reads YAML 1.1 (`on` is a bool, `0o14` a
# string, `<<` merges), so it served only as a cross-check of structure.
#
# This checks that every expected value is well-formed JSON for Python 3.13.
# `NaN` and `-Infinity` (spec example 2.20) are Python's own JSON extensions.
set -eu
cd "$(dirname "$0")/../../tests/fixtures"
for f in yaml-*.yaml.json; do
  python -c 'import json, sys; json.load(open(sys.argv[1], encoding="utf-8"))' "$f"
  echo "ok $f"
done
