# Running a Registry

A minimal registry can be implemented by having a git repository that contains
an index, and a server that contains the compressed `.crate` files created by
[`cargo package`]. Users won't be able to use Cargo to publish to it, but this
may be sufficient for closed environments. The index format is described in
[Registry Index].

A full-featured registry that supports publishing will additionally need to
have a web API service that conforms to the API used by Cargo. The web API is
described in [Registry Web API].

The following is a (non-exhaustive) list of commercial and community-developed
[registries] and tools for supporting registries.

> [!NOTE]
> This list is not an endorsement of any of the registries or tools listed below

## Commercial Registries

* [AWS CodeArtifact](https://docs.aws.amazon.com/codeartifact/latest/ug/using-cargo.html)
* [Azure Artifacts](https://learn.microsoft.com/azure/devops/artifacts/get-started-cargo)
* [Cloudsmith](https://cloudsmith.com/product/formats/cargo)
* [Inedo ProGet](https://docs.inedo.com/docs/proget/feeds/cargo)
* [JFrog Artifactory](https://docs.jfrog.com/artifactory/docs/cargo-repositories)
* [Shipyard.rs](https://shipyard.rs)
* [Sonatype Nexus Repository](https://help.sonatype.com/en/rust-cargo.html)

## Open-source Registries

* [Alexandrie](https://hirevo.github.io/alexandrie/introduction.html)
* [Cratery](https://github.com/cenotelie/cratery)
* [Crates Registry](https://github.com/TalRoni/crates-registry)
* [Estuary](https://github.com/onelson/estuary)
* [Gitea](https://docs.gitea.com/usage/packages/cargo/)
* [gitlab-cargo-shim](https://github.com/w4/gitlab-cargo-shim)
* [Kellnr](https://kellnr.io/)
* [Ktra](https://book.ktra.dev/)
* [Margo](https://github.com/integer32llc/margo)
* [Meuse](https://github.com/mcorbin/meuse)
* [Panamax](https://github.com/panamax-rs/panamax)

## Other tools and libraries

* [cargo index](https://github.com/ehuss/cargo-index) - A demonstration CLI and API, not intended for production use.
* [cargo-http-registry](https://github.com/d-e-s-o/cargo-http-registry) - A cargo registry allowing for quick publishing (and downloading) of crates locally.
* [registry_api](https://github.com/Protryon/registry_api) - Server-side Cargo registry API library.

[Registry Web API]: registry-web-api.md
[Registry Index]: registry-index.md
[`cargo publish`]: ../commands/cargo-publish.md
[`cargo package`]: ../commands/cargo-package.md
[registries]: registries.md
