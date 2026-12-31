/**
 * The version this chart deploys, and the images beside it.
 *
 * `APP_VERSION` is this repository's own crate version, and the package version
 * is the same number. That is deliberate: the gateway and the chart that
 * deploys it are one project and always ship together, so one number is honest
 * where two would only invite them to disagree. Pinning
 * `@radiosilence/mcp-gateway-pulumi@0.7.1` therefore says exactly which gateway
 * you get. CI refuses a release where `Cargo.toml`, `package.json` and this
 * disagree.
 */
export const APP_VERSION = "0.24.0";

export const VERSIONS = {
  gateway: `ghcr.io/radiosilence/mcp-gateway:v${APP_VERSION}`,
} as const;

/**
 * The two images the gateway needs beside it, both moved by hand.
 *
 * Stated as their own const rather than merely left out of anything: which pins
 * are watched and which are a judgement should be readable here, not inferred
 * from an absence.
 */
export const UNTRACKED = {
  /**
   * Postgres publishes patches into the major tag, which is the whole of what
   * is wanted from it. There is no release to follow.
   */
  postgres: "postgres:16",
  /**
   * Moved with the release notes open. Hydra owns the database holding every
   * registered client, and a new release migrates it as it is deployed. The
   * README's "Moving Hydra to another version" says what to back up first and
   * how to go back.
   */
  hydra: "oryd/hydra:v26.2.0",
} as const;

/**
 * The `nonroot` user of the Hydra image above, as numbers: the image names its
 * user, and `runAsNonRoot` can verify only a uid. The ids differ between
 * releases, so check them when moving the pin.
 */
export const HYDRA_USER = { runAsUser: 65532, runAsGroup: 65532 };
