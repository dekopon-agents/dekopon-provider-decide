# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.11.0] - 2026-12-30

- Make Decide’s quick start work with a digest-pinned provider (#27)

## [0.10.0] - 2026-12-30

- feat: put each decide ask row in its own question and default to Jev 1.16 (#26)

## [0.9.0] - 2026-12-30

- test: run decide lists through the released broker in CI (#25)

## [0.8.0] - 2026-12-29

- feat: judge piped rows with decide ask and exact OpenRouter model names (#24)

## [0.7.0] - 2026-12-29

- Document a choose-only Decisions setup and a caller-specific ask grant (#23)

## [0.6.0] - 2026-12-29

- Explain OpenRouter failures and missing decision probabilities (#22)

## [0.5.0] - 2026-12-28

- Report decide component setup failures in the calling tests (#21)

## [0.4.0] - 2026-12-26

- Follow the shared workflows at main (#18)
- Show a working decide choose request and explain rejected inputs (#20)
- Release from main, without a pull request (#19)

## [0.3.0] - 2026-12-25

### Changed

- **Breaking:** `decide` posts to `/api/v1/decisions`, so a policy that names `/api/alpha/decisions` must be updated with it.
- `decide` asks OpenRouter to use only a vendor that promises not to keep the text, and `decide ask --help` says that the `luna` model's vendor may still keep it to look for abuse.
- A 404 from OpenRouter now says that it offered no vendor that promises not to keep the text.

## [0.2.0] - 2026-12-15

### Added

- `decide ask` answers a script's own multiple-choice question about a short text, under the new `decide.ask` permission.

### Changed

- Release builds are size-optimized: the component is about a third smaller, with no behavior change.

## [0.1.3] - 2026-12-06

### Changed

- Update the SDK and test harness to Dekopon 0.106.0 and patched Wasmtime.
- Build releases with wasm-tools 1.264.0.

## [0.1.2] - 2026-11-23

### Changed

- The README uses deployment-neutral wording instead of naming a private deployment.

## [0.1.1] - 2026-10-23

### Fixed

- A null probabilities field no longer refuses a choice when requireProbabilities is false.

## [0.1.0] - 2026-10-16

### Added

- An advisory `decide.choose` provider for native OpenRouter Jev and Luna decisions with typed metadata-only evidence.
