# Backlog

`/factory next` takes the first unchecked item, checks it off (`- [x] … → <job-id>`),
and runs it through the loop. Put one feature on each line, small enough for one
branch. These are starter items; replace them freely.

- [x] Link shortener core: POST /shorten with a URL returns a short code; GET /<code> redirects to it; links persist in a JSON file → 001-link-shortener
- [ ] Home page: a single form to shorten a link, show the short URL, and copy it with one click
- [ ] Rate limiting: cap shorten requests per client IP per minute and return a clear 429 message
- [ ] Click stats: count redirects per code and show them on a /stats/<code> page
