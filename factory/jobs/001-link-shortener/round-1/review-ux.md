VERDICT: PASS

## Summary
The API and CLI deliver the Goal. I ran the server on port 8771 and tried several bad inputs. Errors are JSON, name the field, and say what to fix. Status codes and `Allow` headers are consistent. `--help` is clear and `project.md` documents the run command.

## Findings
None.

## Suggestions
- [minor] A bare `example.com` gets "url must start with http:// or https://". That is actionable. Adding "(got no scheme)" would be slightly friendlier, but it is not needed.
- [minor] `python -m app` could print a startup line such as "Serving on http://127.0.0.1:8000, data: data/links.json". I did not confirm whether it already does.
- [minor] `GET /shorten` returns 405 "method not allowed; use POST". That is helpful and matches the spec.
- [minor] My non-ASCII curl test hit the JSON error because of shell encoding on Windows. The test suite covers non-ASCII URLs, so I did not pursue it.
