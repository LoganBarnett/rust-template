# Judge the environment a rendered service module sets against the spawn's
# manifest.
#
# The binary reads `<prefix>_<flag>`.  The prefix is the server member's
# `app-name` in rust-template.json lowercased with hyphens as underscores.  An
# entry without app-name names its binary after its key.  MergeConfig derives
# the prefix the same way.  The module must set the variables every
# MergeConfig binary reads under that prefix.  A longer prefix, such as one
# derived from the service name, leaves them unset.  Every other lowercase
# variable must carry the prefix too.  Uppercase variables are the platform's
# own, such as PATH, and are not judged.
#
# Returns "ok" or "fail: ...".
{
  lib,
  # The spawn directory.  It holds rust-template.json.
  spawn,
  # The flake output under judgment, named in the failure.
  module,
  # The rendered environment, variable name to value.
  environment,
}: let
  manifest =
    builtins.fromJSON (builtins.readFile (spawn + "/rust-template.json"));
  workspaces = manifest.workspaces or {};
  serverMember =
    lib.findFirst
    (member: (workspaces.${member}.type or null) == "server")
    null
    (lib.attrNames workspaces);
  lowercase =
    lib.filter (key: builtins.match "[a-z].*" key != null)
    (lib.attrNames environment);
in
  if serverMember == null
  then "fail: rust-template.json declares no server member"
  else let
    appName = import ../lib/appNameOf.nix manifest serverMember;
    prefix = lib.replaceStrings ["-"] ["_"] (lib.toLower appName) + "_";
    required = map (flag: prefix + flag) ["log_level" "log_format" "config"];
    missing = lib.filter (name: !(environment ? ${name})) required;
    unprefixed = lib.filter (key: !(lib.hasPrefix prefix key)) lowercase;
  in
    if missing != []
    then
      "fail: ${module} does not set ${lib.concatStringsSep ", " missing}.  "
      + "A binary named ${appName} reads them."
    else if unprefixed != []
    then
      "fail: ${module} sets ${lib.concatStringsSep ", " unprefixed} without "
      + "the ${prefix} prefix of the server app name ${appName}."
    else "ok"
