#!/usr/bin/env bash
# Runs the app's tests on one simulator, against a real server.
#
#   tools/test.sh "iPhone 17" <server binary> <built web app> <postgres url> <folder for the results>
#
# Needs Xcode and PostgreSQL. CI runs it for an iPhone and an iPad
# (.github/workflows/ios.yml).
set -euo pipefail
device="$1" binary="$2" web="$3" database="$4" out="$5"
cd "$(dirname "$0")/.."
mkdir -p "${out}"

python3 tools/test_server.py --binary "${binary}" --web "${web}" --database "${database}" --log "${out}/server.log" >"${out}/server.json" &
server=$!
trap 'kill "${server}" 2>/dev/null || true; wait "${server}" 2>/dev/null || true; rm -f "${out}/server.json"' EXIT

# The app and its tests build while the server starts.
xcodebuild build-for-testing -quiet -project Workspace.xcodeproj -scheme Workspace \
  -destination "platform=iOS Simulator,name=${device}" -derivedDataPath .build/xcode
# A simulator's first start takes minutes of its own, and everything in it is
# slow until it is done.
xcrun simctl bootstatus "${device}" -b >/dev/null
until [ -s "${out}/server.json" ]; do
  kill -0 "${server}" 2>/dev/null || { echo "the test server stopped; see server.log" >&2; exit 1; }
  sleep 1
done

# First what the app asks of a server, without a screen: it says more when wrong.
WORKSPACE_TEST_SERVER="$(cat "${out}/server.json")" swift test --package-path Package --filter RealServer

status=0
TEST_RUNNER_WORKSPACE_TEST_SERVER="$(cat "${out}/server.json")" \
  xcodebuild test-without-building -project Workspace.xcodeproj -scheme Workspace \
  -destination "platform=iOS Simulator,name=${device}" -derivedDataPath .build/xcode \
  -resultBundlePath "${out}/result.xcresult" -collect-test-diagnostics never \
  2>&1 | tee "${out}/tests.log" | grep -E "^Test (Case|Suite)|error:|\*\* TEST" || true
grep -q '\*\* TEST EXECUTE SUCCEEDED \*\*' "${out}/tests.log" || status=1
xcrun xcresulttool export attachments --path "${out}/result.xcresult" --output-path "${out}/pictures" || true
exit "${status}"
