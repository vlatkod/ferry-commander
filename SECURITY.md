# Security

## Report a problem privately

Use GitHub's private vulnerability reporting:
[report a vulnerability](https://github.com/vlatkod/freight-commander/security/advisories/new)
(on the repository page, **Security and quality**, then **Report a vulnerability**). Only the
maintainers can see the report.

Please do not open a public issue, discussion or pull request for a security
problem. If the form is not available, open a
[feature request](https://github.com/vlatkod/freight-commander/issues/new?template=feature-request.yml)
that only asks the maintainers for a private way to reach them. It has one
required field. Give no details of the problem.

Include what you found, the steps to reproduce it, the commit you used and what
an attacker could do with it. Leave out serial numbers, private file names and
other people's data. Test only with your own devices and files.

## What counts

For example:

- a file name or other data from a phone that runs commands, writes outside the
  chosen folder or crashes the app
- any way to make Freight Commander lose, overwrite or expose a user's files
- a weakness in how the project is built or released
- in what is being built for version 1.1: any way to connect, to read files or to learn something
  about a person without being paired and allowed.
  [What a connection over Wi-Fi must withstand](docs/connection-security.md) lists what is
  protected, and what isn't

A bug that loses files but that nobody can trigger on purpose can be reported as
an ordinary [issue](https://github.com/vlatkod/freight-commander/issues).

## Supported versions

Only the [latest release](https://github.com/vlatkod/freight-commander/releases/latest) gets
fixes, as a new release.

## What happens next

A maintainer will read your report and answer in it. There is no guaranteed
response time and no paid bug bounty. Please keep the details private until a fix
is published.
