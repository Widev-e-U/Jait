## Decisions

Choose the read service once for GET and HEAD and use the same decision to dispatch detail reads. Require PATCH for detail changes. Apply the shared private read policy to the three resources, including the detail path that also accepts PATCH. The policy leaves write responses unchanged.

## Verification

Record the retired handlers using signed fixture accounts and fake repository and pull request services. Exercise the isolated Rust binary with the existing fake GitHub command. Check no command runs on login or ownership denial, signed-in HEAD runs the same read command as GET and a body on HEAD cannot edit a pull request. Retain the original approval, denial and explicit write assertions. No network access outside the isolated container is needed.
