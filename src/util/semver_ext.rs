use std::fmt::{self, Display};

use semver::{Comparator, Op, Prerelease, Version, VersionReq};

use super::semver_eval_ext;

pub trait VersionExt {
    fn is_prerelease(&self) -> bool;

    fn to_req(&self, op: Op) -> VersionReq;

    fn to_exact_req(&self) -> VersionReq {
        self.to_req(Op::Exact)
    }

    fn to_caret_req(&self) -> VersionReq {
        self.to_req(Op::Caret)
    }
}

impl VersionExt for Version {
    fn is_prerelease(&self) -> bool {
        !self.pre.is_empty()
    }

    fn to_req(&self, op: Op) -> VersionReq {
        VersionReq {
            comparators: vec![Comparator {
                op,
                major: self.major,
                minor: Some(self.minor),
                patch: Some(self.patch),
                pre: self.pre.clone(),
            }],
        }
    }
}

pub trait VersionReqExt {
    fn matches_prerelease(&self, version: &Version) -> bool;
}

impl VersionReqExt for VersionReq {
    fn matches_prerelease(&self, version: &Version) -> bool {
        semver_eval_ext::matches_prerelease(self, version)
    }
}

const OVERLAY_PREFIX: &str = "0.";

/// The first identifier after `0.` must consist of ASCII letters.
fn has_overlay_label(tag: &str) -> bool {
    let label = tag.split_once('.').map_or(tag, |(label, _)| label);
    !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphabetic())
}

/// Whether `version` follows the downstream release convention, ignoring source settings.
pub(crate) fn is_overlay_version(version: &Version) -> bool {
    matches_overlay_pattern(version.patch, &version.pre)
}

fn matches_overlay_pattern(patch: u64, pre: &Prerelease) -> bool {
    patch > 0
        && pre
            .strip_prefix(OVERLAY_PREFIX)
            .is_some_and(has_overlay_label)
}

fn names_overlay_version(cmp: &Comparator) -> bool {
    cmp.patch
        .is_some_and(|patch| matches_overlay_pattern(patch, &cmp.pre))
}

/// `x.y.(z + 1)-0.<letters>[.*]` is a downstream release of `x.y.z`.
pub(crate) fn upstream_version(version: &Version) -> Version {
    if is_overlay_version(version) {
        Version::new(version.major, version.minor, version.patch - 1)
    } else {
        version.clone()
    }
}

/// Accept the locked release or a newer downstream release of the same upstream version.
pub(crate) fn is_overlay_update(candidate: &Version, locked: &Version) -> bool {
    locked == candidate
        || (is_overlay_version(candidate)
            && candidate > locked
            && upstream_version(candidate)
                .cmp_precedence(&upstream_version(locked))
                .is_eq())
}

/// Controls how a version requirement is matched.
#[derive(Clone, Copy, Debug)]
pub enum VersionReqMatchMode {
    /// Use [`semver::VersionReq`] matching semantics.
    Default,
    /// Additionally match SemVer-compatible pre-release versions.
    Prerelease,
    /// Match downstream releases against their upstream version, except bounds that
    /// name a downstream release explicitly.
    Overlay,
}

#[derive(PartialEq, Eq, Hash, Clone, Debug)]
pub enum OptVersionReq {
    Any,
    Req(VersionReq),
    /// The exact locked version and the original version requirement.
    Locked(Version, VersionReq),
    /// The exact requested version and the original version requirement.
    ///
    /// This looks identical to [`OptVersionReq::Locked`] but has a different
    /// meaning, and is used for the `--precise` field of `cargo update`.
    /// See comments in [`OptVersionReq::matches`] for more.
    Precise(Version, VersionReq),
}

impl OptVersionReq {
    pub fn exact(version: &Version) -> Self {
        OptVersionReq::Req(version.to_exact_req())
    }

    /// Return the version range to query for `locked` and newer downstream releases of
    /// its upstream version, such as `>=1.2.3, <1.2.4-1` for `1.2.3`. The range also
    /// admits other pre-releases, so callers should still check candidates with
    /// [`is_overlay_update`] and the dependency's requirement.
    pub(crate) fn overlay_candidates(locked: &Version) -> Self {
        let base = upstream_version(locked);
        let Some(patch) = base.patch.checked_add(1) else {
            return Self::exact(locked);
        };
        let mut req = locked.to_req(Op::GreaterEq);
        req.comparators.push(Comparator {
            op: Op::Less,
            major: base.major,
            minor: Some(base.minor),
            patch: Some(patch),
            // Use a prerelease bound so SemVer considers prereleases of the next patch.
            // For example, <1.2.4-1 admits all 1.2.4-0.* because 0 sorts before 1.
            pre: Prerelease::new("1").unwrap(),
        });
        Self::Req(req)
    }

    // Since some registries have allowed crate versions to differ only by build metadata,
    // A query using OptVersionReq::exact return nondeterministic results.
    // So we `lock_to` the exact version were interested in.
    pub fn lock_to_exact(version: &Version) -> Self {
        OptVersionReq::Locked(version.clone(), version.to_exact_req())
    }

    pub fn is_exact(&self) -> bool {
        match self {
            OptVersionReq::Any => false,
            OptVersionReq::Req(req) | OptVersionReq::Precise(_, req) => {
                req.comparators.len() == 1 && {
                    let cmp = &req.comparators[0];
                    cmp.op == Op::Exact && cmp.minor.is_some() && cmp.patch.is_some()
                }
            }
            OptVersionReq::Locked(..) => true,
        }
    }

    pub fn lock_to(&mut self, version: &Version, mode: VersionReqMatchMode) {
        assert!(
            self.matches(version, mode),
            "cannot lock {self} to {version}"
        );
        use OptVersionReq::*;
        let version = version.clone();
        *self = match self {
            Any => Locked(version, VersionReq::STAR),
            Req(req) | Locked(_, req) | Precise(_, req) => Locked(version, req.clone()),
        };
    }

    /// Makes the requirement precise to the requested version.
    ///
    /// This is used for the `--precise` field of `cargo update`.
    pub fn precise_to(&mut self, version: &Version) {
        use OptVersionReq::*;
        let version = version.clone();
        *self = match self {
            Any => Precise(version, VersionReq::STAR),
            Req(req) | Locked(_, req) | Precise(_, req) => Precise(version, req.clone()),
        };
    }

    pub fn is_precise(&self) -> bool {
        matches!(self, OptVersionReq::Precise(..))
    }

    /// Gets the version to which this req is precise to, if any.
    pub fn precise_version(&self) -> Option<&Version> {
        match self {
            OptVersionReq::Precise(version, _) => Some(version),
            _ => None,
        }
    }

    pub fn is_locked(&self) -> bool {
        matches!(self, OptVersionReq::Locked(..))
    }

    /// Gets the version to which this req is locked, if any.
    pub fn locked_version(&self) -> Option<&Version> {
        match self {
            OptVersionReq::Locked(version, _) => Some(version),
            _ => None,
        }
    }

    pub fn matches(&self, version: &Version, mode: VersionReqMatchMode) -> bool {
        match self {
            OptVersionReq::Any => true,
            OptVersionReq::Req(req) => match mode {
                VersionReqMatchMode::Default => req.matches(version),
                VersionReqMatchMode::Overlay if is_overlay_version(version) => {
                    // Bounds that name a downstream release compare its full version.
                    // Other bounds compare its upstream version.
                    let upstream = upstream_version(version);
                    req.comparators.iter().all(|c| {
                        if names_overlay_version(c) {
                            semver_eval_ext::matches_prerelease_comparator(req, c, version)
                        } else {
                            c.matches(&upstream)
                        }
                    })
                }
                VersionReqMatchMode::Prerelease | VersionReqMatchMode::Overlay => {
                    req.matches(version)
                        || (version.is_prerelease() && req.matches_prerelease(version))
                }
            },
            OptVersionReq::Locked(v, _) => {
                // Generally, cargo is of the opinion that semver metadata should be ignored.
                // If your registry has two versions that only differing metadata you get the bugs you deserve.
                // We also believe that lock files should ensure reproducibility
                // and protect against mutations from the registry.
                // In this circumstance these two goals are in conflict, and we pick reproducibility.
                // If the lock file tells us that there is a version called `1.0.0+bar` then
                // we should not silently use `1.0.0+foo` even though they have the same version.
                v == version
            }
            OptVersionReq::Precise(v, _) => {
                // This is used for the `--precise` field of cargo update.
                //
                // Unfortunately crates.io allowed versions to differ only
                // by build metadata. This shouldn't be allowed, but since
                // it is, this will honor it if requested.
                //
                // In that context we treat a requirement that does not have
                // build metadata as allowing any metadata. But, if a requirement
                // has build metadata, then we only allow it to match the exact
                // metadata.
                v.major == version.major
                    && v.minor == version.minor
                    && v.patch == version.patch
                    && v.pre == version.pre
                    && (v.build == version.build || v.build.is_empty())
            }
        }
    }
}

impl Display for OptVersionReq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OptVersionReq::Any => f.write_str("*"),
            OptVersionReq::Req(req)
            | OptVersionReq::Locked(_, req)
            | OptVersionReq::Precise(_, req) => Display::fmt(req, f),
        }
    }
}

impl From<VersionReq> for OptVersionReq {
    fn from(req: VersionReq) -> Self {
        OptVersionReq::Req(req)
    }
}

#[cfg(test)]
mod matches_prerelease {
    use semver::VersionReq;

    use super::OptVersionReq;
    use super::Version;
    use super::VersionReqMatchMode;

    #[test]
    fn overlay_label() {
        for version in ["1.2.4-0.dev", "1.2.4-0.Acme.1.rc-2+build"] {
            assert!(
                super::is_overlay_version(&Version::parse(version).unwrap()),
                "{version}"
            );
        }
        for version in [
            "1.2.4-0",
            "1.2.4-0.16.0",
            "1.2.4-0.dev3",
            "1.2.4-0.dev-build.1",
            "1.3.0-0.dev.1",
        ] {
            assert!(
                !super::is_overlay_version(&Version::parse(version).unwrap()),
                "{version}"
            );
        }
    }

    #[test]
    fn overlay_candidates() {
        let base = Version::new(1, 2, 3);
        let first = Version::parse("1.2.4-0.acme.1").unwrap();
        let second = Version::parse("1.2.4-0.acme.2").unwrap();
        for mode in [VersionReqMatchMode::Default, VersionReqMatchMode::Overlay] {
            for locked in [&base, &first] {
                let req = OptVersionReq::overlay_candidates(locked);
                assert!(req.matches(locked, mode));
                assert!(req.matches(&second, mode));
                assert!(!req.matches(&Version::new(1, 2, 2), mode));
                assert!(!req.matches(&Version::new(1, 2, 4), mode));
            }
        }

        let last = Version::new(1, 2, u64::MAX);
        assert_eq!(
            OptVersionReq::overlay_candidates(&last),
            OptVersionReq::exact(&last)
        );
    }

    #[test]
    fn prerelease() {
        // As of the writing, this test is not the final semantic of pre-release
        // semver matching. Part of the behavior is buggy. This test just tracks
        // the current behavior of the unstable `--precise <prerelease>`.
        //
        // The below transformation proposed in the RFC is hard to implement
        // outside the semver crate.
        //
        // ```
        // >=1.2.3, <2.0.0 -> >=1.2.3, <2.0.0-0
        // ```
        //
        // The upper bound semantic is also not resolved. So, at least two
        // outstanding issues are required to be fixed before the stabilization:
        //
        // * Bug 1: `x.y.z-pre.0` shouldn't match `x.y.z`.
        // * Upper bound: Whether `>=x.y.z-0, <x.y.z` should match `x.y.z-0`.
        //
        // See the RFC 3493 for the unresolved upper bound issue:
        // https://rust-lang.github.io/rfcs/3493-precise-pre-release-cargo-update.html#version-ranges-with-pre-release-upper-bounds
        let cases = [
            //
            ("1.2.3", "1.2.3-0", false),
            ("1.2.3", "1.2.3-1", false),
            ("1.2.3", "1.2.4-0", true),
            //
            (">=1.2.3", "1.2.3-0", false),
            (">=1.2.3", "1.2.3-1", false),
            (">=1.2.3", "1.2.4-0", true),
            //
            (">1.2.3", "1.2.3-0", false),
            (">1.2.3", "1.2.3-1", false),
            (">1.2.3", "1.2.4-0", true),
            //
            (">1.2.3, <1.2.4", "1.2.3-0", false),
            (">1.2.3, <1.2.4", "1.2.3-1", false),
            (">1.2.3, <1.2.4", "1.2.4-0", false), // upper bound semantic
            //
            (">=1.2.3, <1.2.4", "1.2.3-0", false),
            (">=1.2.3, <1.2.4", "1.2.3-1", false),
            (">=1.2.3, <1.2.4", "1.2.4-0", false), // upper bound semantic
            //
            (">1.2.3, <=1.2.4", "1.2.3-0", false),
            (">1.2.3, <=1.2.4", "1.2.3-1", false),
            (">1.2.3, <=1.2.4", "1.2.4-0", true),
            //
            (">=1.2.3-0, <1.2.3", "1.2.3-0", true), // upper bound semantic
            (">=1.2.3-0, <1.2.3", "1.2.3-1", true), // upper bound semantic
            (">=1.2.3-0, <1.2.3", "1.2.4-0", false),
            //
            ("1.2.3", "2.0.0-0", false), // upper bound semantics
            ("=1.2.3-0", "1.2.3", false),
            ("=1.2.3-0", "1.2.3-0", true),
            ("=1.2.3-0", "1.2.4", false),
            (">=1.2.3-2, <1.2.3-4", "1.2.3-0", false),
            (">=1.2.3-2, <1.2.3-4", "1.2.3-3", true),
            (">=1.2.3-2, <1.2.3-4", "1.2.3-5", false), // upper bound semantics
        ];
        for (req, ver, expected) in cases {
            let version_req = OptVersionReq::Req(req.parse().unwrap());
            let version = ver.parse().unwrap();
            let matched = version_req.matches(&version, VersionReqMatchMode::Prerelease);
            assert_eq!(expected, matched, "req: {req}; ver: {ver}");
        }
    }

    #[test]
    fn opt_version_req_matches_prerelease() {
        let req_ver: VersionReq = "^1.2.3-rc.0".parse().unwrap();
        let to_ver: Version = "1.2.3-rc.0".parse().unwrap();

        let req = OptVersionReq::Req(req_ver.clone());
        assert!(req.matches(&to_ver, VersionReqMatchMode::Prerelease));

        let req = OptVersionReq::Locked(to_ver.clone(), req_ver.clone());
        assert!(req.matches(&to_ver, VersionReqMatchMode::Prerelease));

        let req = OptVersionReq::Precise(to_ver.clone(), req_ver.clone());
        assert!(req.matches(&to_ver, VersionReqMatchMode::Prerelease));
    }
}
