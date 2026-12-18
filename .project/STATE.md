# Project state — Mot à Mot

- Workflow: [OpenGSD Path](https://github.com/open-gsd/gsd-path/blob/main/WORKFLOW.md), applied manually. No harness extension or hooks configured.
- GitHub repository: `gmoigneu/motamot`.
- Current phase: **Distribution**. The user narrowed v1 to plain transcripts, required multi-hour recordings, chunk/retry/reassembly, confirmed one meeting per queue, set AGPL-3.0, and requested implementation.
- Lane: standard. API contract, long-recording behavior, and Windows release verification introduce cross-wave risk.
- Handoff: [Intent](intent/INTENT.md) → [Research and decisions](research/RESEARCH.md) → [Plan and validation](plan/PLAN.md).

## Resume here

1. Complete the interactive clean-machine Windows 11 check on x64 and ARM64.
2. Provision a billable project key for a live test with consented speech. Test both a short recording and a representative multi-hour meeting. Review boundary accuracy, runtime, and quotas. No live upload has been made from this checkout.
3. Tag releases to have GitHub Actions build and publish both Windows binaries with matching source, notices, and checksums. Speaker attribution, alignment of simultaneous recordings, and restart-resume are deferred.
