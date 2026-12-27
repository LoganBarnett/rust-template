# Decides what the merge-when-green flow does with one pull request.
# test-merge-when-green.sh covers every branch.
#
# An approval is a maintainer's comment with a line that is exactly the marker.
# It approves the head commit at the time it was written.  The head branch's
# activity dates the push that made a commit the head.  The CI run only says
# whether that commit is green.

def trimmed: gsub("^\\s+|\\s+$"; "");
def at: fromdateiso8601;
def commits: if . == 1 then "1 commit" else "\(.) commits" end;

.marker as $marker
| .permissions as $permissions
| .pr as $pr
| .trigger_comment_id as $asked_id
| $pr.head_sha[0:7] as $sha
| (
    .runs
    # A fork can reuse this branch name.  Its runs are not this build.
    | map(select(.head_repository == $pr.head_repo))
    | sort_by(.created_at | at)
    | last
  ) as $build
| (
    .head_activity
    # A force-push can return the head to an earlier commit.  The newest entry
    # dates the head.
    | map(select(.after == $pr.head_sha))
    | max_by(.timestamp | at)
  ) as $pushed
| [
    .comments[]
    | select(.body | split("\n") | any(trimmed == $marker))
    | select($permissions[.user.login] | IN("admin", "write"))
  ] as $approvals
| ($approvals | any(.id == $asked_id)) as $asked
| (
    if $pr.state != "open" then
      {verdict: "ignore"}
    elif ($approvals | length) == 0 then
      {verdict: "ignore"}
    elif $pushed == null then
      {
        verdict: "undated",
        message: (
          "GitHub has no record of when `\($sha)` became the head, so no "
          + "`\($marker)` can be matched to it.  Push again or merge by hand."
        )
      }
    # Both times are whole seconds.  A tie is stale, so a push in the same
    # second cannot ride on the approval.
    elif $approvals | all((.created_at | at) <= ($pushed.timestamp | at)) then
      {
        verdict: "stale",
        message: (
          "That `\($marker)` was not written after `\($sha)` was pushed.  "
          + "Comment `\($marker)` again."
        )
      }
    elif $build == null or $build.head_sha != $pr.head_sha then
      {
        verdict: "unbuilt",
        message: (
          "No CI run has started for `\($sha)` yet.  "
          + "This will merge once one passes."
        )
      }
    elif $build.status != "completed" then
      {
        verdict: "armed",
        message: "This will merge once CI passes on `\($sha)`."
      }
    elif $build.conclusion != "success" then
      {
        verdict: "red",
        message: "CI concluded `\($build.conclusion)` on `\($sha)`, so there is nothing to merge."
      }
    elif .behind_by > 0 then
      {
        verdict: "behind",
        message: "CI passed on `\($sha)`, but the branch is \(.behind_by | commits) behind `\($pr.base_ref)`.  Update the branch, then comment `\($marker)` again."
      }
    else
      {verdict: "merge"}
    end
  ) as $outcome
| {
    verdict: $outcome.verdict,
    message: ($outcome.message // ""),
    # A maintainer who just asked always gets an answer.  A branch that fell
    # behind and a head with no push on record are reported on either trigger.
    # Nothing else would say why the pull request is still open.
    notify: (
      $outcome.message != null
      and ($asked or ($outcome.verdict | IN("behind", "undated")))
    ),
    pr_number: $pr.number,
    head_sha: $pr.head_sha,
    base_ref: $pr.base_ref
  }
