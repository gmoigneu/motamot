# Project state — Mot à Mot

- Workflow: [OpenGSD Path](https://github.com/open-gsd/gsd-path/blob/main/WORKFLOW.md), applied manually. No harness extension or hooks configured.
- GitHub repository: `gmoigneu/motamot`.
- Current phase: **Build**. The user narrowed v1 to plain transcripts, required multi-hour recordings, chunk/retry/reassembly, confirmed one meeting per queue, set AGPL-3.0, and requested implementation.
- Lane: standard. API contract, long-recording behavior, and Windows release verification introduce cross-wave risk.
- Handoff: [Intent](intent/INTENT.md) → [Research and decisions](research/RESEARCH.md) → [Plan and validation](plan/PLAN.md).

## Resume here

1. Run the locked Linux checks and Windows build/tests; complete the interactive clean-machine Windows 11 check.
2. Provision a billable project key for a live test with consented speech. Test both a short recording and a representative multi-hour meeting. Review boundary accuracy, runtime, and quotas. No live upload has been made from this checkout.
3. Prepare the version-matched AGPL source and third-party notices before distributing a binary. Speaker attribution, alignment of simultaneous recordings, and restart-resume are deferred.
