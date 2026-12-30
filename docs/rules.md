# What must be true

Each rule has a test that can fail. A test on an idle, small or empty example doesn't count when the rule is about something changing, large or interrupted. The rules of a step are added, and reviewed, before the step starts.

## Step 0: name, checks and updates

| No. | Rule | Test |
|---|---|---|
| 0.1 | The repository and the program are called `ras-commander-desktop`. Settings and earlier runs from before the rename still work, and the old address of the repository leads to the new one | A settings file with a saved engine path and a folder of earlier runs, both made by the old program, work in the new one. An agent connection has a new address and key at each start, so there is none to carry over |
| 0.2 | Nothing gets into `main` without the checks and a review by another provider | A pull request with a failing test, one without a receipt, and one changed after its review can't be merged |
| 0.3 | One pull request per update. All RustGIS crates use the same released tag. The lock file is committed and used | The build is locked on Windows. The map tests give the same values, and the pictures are compared by eye |
| 0.4 | [terrio](https://github.com/opengeos/terrio) is pinned to a release, with only its HEC-RAS part switched on. Coordinate systems pass between it and RustGIS as text only | `cargo tree -d` is in the pull request. A model with an unusual projection lands in the same place |
| 0.5 | Layers move to terrio one kind at a time, with our reader as the named fallback. Area and cell number, wet or dry, depth never below zero and the cell speed stay the same. What is skipped is listed | Same places and values on all test models, including two areas with overlapping numbers, one bad cell and one refused layer. A million cells take at most 1.1 times today's time and memory (*goal*) |
| 0.6 | A weekly look for known security holes and for new versions of RustGIS, terrio, the engines and RAS Commander writes one issue. Updates are pull requests like any other, one per set that fits together | The look names a library with a known hole. A made-up incompatible update is stopped by the checks |
