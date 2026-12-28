# appNameOf - the app name a manifest records for a workspace member.
#
# A cli or server entry in rust-template.json names its binary in `app-name`.
# An entry that leaves it unset names the binary after its own key, the crate
# directory.  The MergeConfig derive falls back the same way.
#
#   foundation.lib.appNameOf manifest "server"
manifest: member: manifest.workspaces.${member}.app-name or member
