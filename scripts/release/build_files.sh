#!/usr/bin/env bash
# Keeps the installers of a build in private storage (Cloudflare R2).
#
# This repository is public, so anyone with a GitHub account could download them as workflow
# artifacts, trial builds and drafts included. A release has its installers attached. What is kept
# here for a release also has the packages installed apps update themselves with.
#
#   build_files.sh put <name> <folder>         keep the folder's files as <name> of this run
#   build_files.sh get <run> <name> <folder>   fetch them, from this run or another; for a tag
#                                              such as v0.2.0, all files of that release
#   build_files.sh release <tag> <folder>      keep the files of a released version
#
# Needs R2_ACCOUNT_ID, R2_BUCKET_NAME, AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY.
set -euo pipefail

for name in R2_ACCOUNT_ID R2_BUCKET_NAME AWS_ACCESS_KEY_ID AWS_SECRET_ACCESS_KEY; do
  if [[ -z "${!name:-}" ]]; then
    echo "build_files.sh: $name is empty. Set the R2 secrets of the repository." >&2
    exit 1
  fi
done
export AWS_DEFAULT_REGION=auto
export AWS_REQUEST_CHECKSUM_CALCULATION=when_required
export AWS_RESPONSE_CHECKSUM_VALIDATION=when_required
# Git Bash on Windows would turn the arguments that look like paths into Windows paths.
export MSYS_NO_PATHCONV=1

copy() {
  aws s3 cp "$1" "$2" --recursive --only-show-errors \
    --endpoint-url "https://${R2_ACCOUNT_ID}.r2.cloudflarestorage.com"
}

# `aws s3 cp --recursive` succeeds when there is nothing to copy.
need_files() {
  if [[ -z "$(find "$1" -type f -print -quit 2>/dev/null)" ]]; then
    echo "build_files.sh: no files in $1" >&2
    exit 1
  fi
}

case "${1:-}" in
  put)
    need_files "$3"
    copy "$3" "s3://${R2_BUCKET_NAME}/builds/${GITHUB_RUN_ID}/$2/"
    ls -l "$3"
    ;;
  get)
    mkdir -p "$4"
    from="builds/$2/$3"
    if [[ "$2" == v* ]]; then from="releases/$2"; fi
    copy "s3://${R2_BUCKET_NAME}/${from}/" "$4"
    need_files "$4"
    ls -l "$4"
    ;;
  release)
    need_files "$3"
    copy "$3" "s3://${R2_BUCKET_NAME}/releases/$2/"
    ;;
  *)
    sed -n '2,12p' "$0" >&2
    exit 2
    ;;
esac
