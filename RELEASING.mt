# Releasing %Text

Two crates are published to crates.io: `modtext-schema`, the stored form of a
document, and `modtext`, which depends on it.  They share one version, set in
the workspace's `Cargo.toml`.

Publishing cannot be undone.  A version can be yanked, and it can never be
replaced or used again.  So everything up to the last step publishes nothing,
and the last step is a separate, deliberate one.

The steps are recipes in the `justfile`.  Each is a script in `scripts`, which
can be run without `just`.

## Before a release

#) Set the version in `Cargo.toml`, in both places it appears: the workspace's
own, and the one `modtext` asks of `modtext-schema`.
#) Say what changed in `CHANGELOG.mt`, under the version being released, as it
will read once the release is out.
#) Run `just readmes` if any README changed.
#) Commit, so that the working tree is clean and on `main`.

## Checking a candidate

```sh
just release-prepare
just release-plan
just release
```

-) `release-prepare` fetches what the checks depend on.  It is the only one of
the three which may use the network to fetch code.
-) `release-plan` lists what would be published, in the order it would be.  It
reads nothing from the network and changes nothing.
-) `release` asks the registry which of those versions exist already, then runs
every check.  On its own it publishes and tags nothing, and says so when it is
done.

The checks are `scripts/check-release.sh`, which is also what CI runs:

-) the release driver's own tests;
-) formatting, the tests, clippy with warnings as errors, and the documentation
with warnings as errors;
-) the tree-sitter grammar's tests, where the `tree-sitter` tool is installed;
-) that each package holds its licenses and a README, and nothing which is not
the crate's;
-) that each crate builds from the archive which would be uploaded, `modtext`
against the archive of `modtext-schema`;
-) that a separate crate, `scripts/consumer`, builds and runs against those
archives and nothing else of the checkout, as a user of the published crates
would.

## Publishing

```sh
just release --i-know-what-i-am-doing
```

Publishing is never what happens by default.  It takes that flag, spelled out
in full: no shorter form of it is accepted.

This needs a clean working tree on `main`, and uses the registry credentials
Cargo is configured with.  It runs the checks again, then for each crate in
order: publishes it, waits until the registry shows that exact version, and
makes a tag named for the crate and version, such as `modtext/v0.1.0`.

It does not push, and it leaves nothing to commit.  Look over what was
published, then push the tags:

```sh
git push origin --tags
```

A crate whose version the registry already has is passed over, so a release
which stopped part way can be run again.  A version which has been yanked stops
the release: choose a new version.  If the registry refuses an upload for coming
too soon after another and says when to try again, the driver waits until then,
up to an hour and three times for a crate.

`--crate NAME` and `--exclude NAME` choose which crates to release.  A crate left
out which another depends on must already be published at the version the
checkout has.

## Afterward

```sh
just release-status
```

This asks the registry what is published and prints the answer.  A tag is not
evidence that a crate was published; the registry is.

Then, somewhere outside the checkout, install the published command and use it:

```sh
cargo install modtext
modtext --help
```

and check that the documentation built on docs.rs.
