# TermApp

TermOne, TermTwo, TermThree and TermFour: one terminal app built as four independent applications
(`app.term.one`, `app.term.two`, `app.term.three`, `app.term.four`). They share all code and differ
only in application id, name and icon colour.

Related repositories: [TP](https://github.com/Term-org/TP) (packages and bootstrap),
[TCP](https://github.com/Term-org/TCP) (community packages).

## Building

CI builds every flavor on each push to `main` and stores the unsigned release APKs as the artifact
`apks`. Pull requests only build the `termone` debug variant.

Local builds need JDK 17, the Android SDK with NDK 26.1.10909125 and CMake 3.22.1, and Gradle 8.10:

    gradle :app:assembleRelease

## Releasing

You choose the tag. Either of these starts a release:

- **Actions > CI > Run workflow**, and type the tag in the `tag` field, for example `v0.2.0`.
- Push the tag yourself: `git tag v0.2.0 && git push origin v0.2.0`.

CI builds that commit with the version of the tag (`versionName` 0.2.0, `versionCode` major *
1000000 + minor * 1000 + patch). When CI has finished and succeeded, **Release** starts by itself:
it takes the APKs of that CI run without building again, checks the application id, `versionName`
and `versionCode` of every APK against the tag, signs them and publishes them in the Releases tab.
If the tag does not exist yet, it is created on the commit that CI built.

A CI run without a tag (a push to `main`) only builds. A release is refused when the tag already
has a release or points at another commit. To release again from an earlier CI run, run
**Release** by hand with the number of that run.

Required secrets: `SIGNING_KEYSTORE_BASE64`, `SIGNING_KEYSTORE_PASSWORD`, `SIGNING_KEY_ALIAS`,
`SIGNING_KEY_PASSWORD`.

## Bootstrap

The first start downloads the base system (bash, coreutils, apt) from the TP releases. The app
targets API 28 on purpose, because Android 10 and later block running binaries from the app data
directory for newer targets.

## Docs

for more documentation, open [documentations](./DOCS.md) for more info

## Licensed

the app uses [GNUv3.0](./LICENSE)

## Support

support us by forking or stars this repo