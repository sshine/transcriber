# Put the rust-overlay toolchain in front of the nixpkgs one. Every perSystem
# module sees this pkgs, so the package and the devshell cannot disagree about
# the compiler.
{ inputs, ... }: {
  perSystem = { system, ... }: {
    _module.args.pkgs = import inputs.nixpkgs {
      inherit system;
      overlays = [ inputs.rust-overlay.overlays.default ];
    };
  };
}
