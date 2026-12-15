# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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
