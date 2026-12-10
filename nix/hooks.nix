{ inputs, ... }: {
  imports = [ inputs.hk-nix.flakeModules.default ];

  perSystem =
    {
      config,
      lib,
      pkgs,
      ...
    }:
    let
      treefmt = lib.getExe config.treefmt.build.wrapper;
    in
    {
      hk-nix.settings.hooks = {
        "pre-commit" = {
          fix = true;
          stash = "git";
          steps.treefmt = {
            glob = "**/*";
            check = "${treefmt} --fail-on-change --no-cache {{files}}";
            fix = "${treefmt} {{files}}";
          };
        };

        "commit-msg".steps.conventional.builtin = config.hk-nix.builtins.check_conventional_commit;

        "pre-push".steps.deadnix = {
          glob = "*.nix";
          check = "${lib.getExe pkgs.deadnix} --fail {{files}}";
        };
      };
    };
}
