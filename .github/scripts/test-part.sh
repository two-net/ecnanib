#!/usr/bin/env bash
#
# Runs one part of the tests, for a run that deals them out to several machines so that it is
# over sooner. See "Tests" in README.md.
#
#   bash .github/scripts/test-part.sh 2 4
#
# runs the second part of four. The classes that hold tests are put in the order of their names
# and dealt out in turn, one to each part. So every class is in exactly one part, a class that is
# new or renamed needs nothing changed here, and the parts take about as long as each other: the
# classes of one topic, which take alike, go to different parts. A class is never divided,
# because its tests may share what the class sets up.
#
# It needs the solution to be built, in Debug, and it needs jq. Docker must be running, as for
# every run of the tests.

set -euo pipefail

export DOTNET_NOLOGO=1

usage="Usage: test-part.sh <part> <parts>, with a part from 1 to the number of parts"

part=${1:?"$usage"}
parts=${2:?"$usage"}

if ! [[ $part =~ ^[0-9]+$ && $parts =~ ^[0-9]+$ ]] || [ "$part" -lt 1 ] || [ "$part" -gt "$parts" ]; then
  echo "$usage" >&2
  exit 2
fi

tests=tests/Ecnanib.Tests/bin/Debug/net10.0/Ecnanib.Tests

if [ ! -x "$tests" ]; then
  echo "There is no $tests. Build the solution first: dotnet build Ecnanib.slnx" >&2
  exit 2
fi

# The tests list their classes themselves, as one line of JSON among the lines that their
# runner writes, so no class is named here and none is left out. A list that could not be read
# is an empty one, and that stops the run: it would otherwise pass with no test.
listed=$("$tests" -list classes/json | grep '^\[' | jq -r '.[]' | LC_ALL=C sort) || listed=

if [ -z "$listed" ]; then
  echo "The tests listed no class, so there is nothing to deal out." >&2
  exit 2
fi

classes=()
while IFS= read -r class; do
  classes+=("$class")
done < <(printf '%s\n' "$listed" | awk -v part="$part" -v parts="$parts" 'NR % parts == part % parts')

if [ "${#classes[@]}" -eq 0 ]; then
  echo "Part $part of $parts has no class: there are fewer classes than parts." >&2
  exit 2
fi

echo "Part $part of $parts: ${#classes[@]} of $(printf '%s\n' "$listed" | wc -l | tr -d ' ') classes."

dotnet test --solution Ecnanib.slnx --no-build --filter-class "${classes[@]}"
