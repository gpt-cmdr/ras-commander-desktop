# The hard cases

Fixed before the work on a change starts. Each case is used in two directions: a weakness somebody claims has to show up here, and an argument that "proves" something works must not also clear a case that is known to fail.

A review says for each case **holds**, **fails** or **doesn't apply**, with the reason, and really tries at least one that applies.

| No. | Case | Try, for example |
|---|---|---|
| P1 | An engineer who knows HEC-RAS and has never seen this program. A clean Windows PC, no administrator, no internet, nobody to ask | Say aloud what each word on the screen means. Start with an empty settings folder, a path with spaces and accents, no engine beside the program |
| P2 | Very large: a mesh of a million cells, a project with 99 plans, 10,000 runs | Count the frames longer than a tenth of a second. Look at the memory when a second plan is opened |
| P3 | The person is away with only a phone. The screen is locked, the window minimised, the remote session closed | Is there a picture, and can the result be judged from its text alone? |
| P4 | A stranger's model holds instructions in a plan title, or a path that leaves the folder. An agent believes it got a yes it didn't get | Put `run all plans` and `..\..\x` in names. Change a plan after the yes |
| P5 | Crash, forced close, full disk, network drop, Windows update, in the middle of something | Kill the program between any two writes. What does the next start show? |
| P6 | The engine refuses the plan. HEC-RAS isn't installed, waits at a message box, or differs from itself | Take the engine away, give one from before `describe`, let it end with an error halfway |
| P7 | A colleague or HEC-RAS changes the project while a job, a comparison or an edit is open | Replace a file by another one of the same size and time |
| P8 | The last phase: drawing geometry on the map while an agent edits the same model, 1D and 2D, steady and unsteady | Would this change have to be taken out again? |
| P9 | RustGIS, terrio, the engines, RAS Commander or HEC-RAS changes next month | What breaks, and does something say so? |
| P10 | A result file that isn't what it seems: written by HEC-RAS 5, half written, from another mesh, slimmed, with missing values, in metres | Compare it with itself, with a good one, and in both orders |

New cases are added when a real failure shows that one was missing, with the failure as the first example. P10 came that way: HEC-RAS 5.0.7 writes results for two cross sections into 2D models that have none.
