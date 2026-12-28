# The project manifest with one workspace member recorded.  The input is
# rust-template.json, or null for a project that has none yet.

.workspaces[$name] = (
  {"release-binary": $release, "type": $type}
  + (if $type == "lib" then {} else {"app-name": $app} end)
)
# A server enables foundation's auth feature.  Its TLS stack links Apple
# frameworks.  So a server turns on the opt-in that wires the Apple SDK into
# the darwin cross-build through foundation.lib.pkgsUnfreeFor.
| .["apple-frameworks"] = (
    if $type == "server" then true else .["apple-frameworks"] // false end
  )
