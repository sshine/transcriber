{ self, ... }: {
  flake.nixosModules.default = import ./_module.nix { inherit self; };
}
