# Security policy

## Reporting a vulnerability

Please do not open a public issue for a security problem.

Report it privately through GitHub: open the **Security** tab of this repository and choose **Report a vulnerability**. Include the version (shown at the bottom left of the library), what you did, and what happened.

If that button is not there, open an issue titled "Security contact" with no details, and a private channel will be arranged.

You will get a reply as soon as possible. Fixes ship in the next release on the [Releases](https://github.com/Kelick79/MangaReadersRoom/releases) page.

## Supported versions

Only the latest release receives security fixes.

## Scope

Manga Readers Room opens local files (images, ZIP/CBZ, PDF, text). Problems such as a crafted file that crashes the app, runs code, or reads files outside the opened book are in scope. The optional online book-info lookup sends only series names; anything that leaks more than that is in scope too.
