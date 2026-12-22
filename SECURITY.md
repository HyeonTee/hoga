# Security policy

hoga sends orders and reads account data with a user's brokerage keys. A flaw in it can cost money or leak credentials, so reports are taken seriously.

## Reporting a vulnerability

Report privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Do not open a public issue or pull request for a suspected vulnerability.

Include what you can of the following.

- The crate and version, and the broker and server (paper or live) involved.
- What happens, and what you expected to happen.
- The smallest code that shows it.

Mask app keys, app secrets, tokens and account numbers before sending anything. A report never needs a real one.

You should get a first answer within seven days. If the report is accepted, a fix is released and the reporter is credited in the changelog unless they ask not to be.

## Supported versions

Fixes go into the latest released version of each crate. Older versions are not patched.

## What counts

Examples of what should be reported privately:

- A secret or an account number appearing in a log line, an error message or `Debug` output.
- An order, amend or cancel request being sent more than once, or sent when the caller did not ask for it.
- A request reaching the live server from a client built for the paper server, or an order leaving a read-only client.
- A broker response that makes the library panic, hang, or report a wrong price, quantity or order state.
- Credentials sent to a host other than the broker's, or over a connection that is not encrypted without the caller choosing that.

Faults in a broker's own service are outside this policy; report those to the broker. Ordinary bugs that carry no such risk belong in the public issue tracker.
