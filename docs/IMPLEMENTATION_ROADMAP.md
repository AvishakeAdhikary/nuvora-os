# Roadmap

A milestone closes only when its exit test passes. Items that need the board stay UNVERIFIED until it is available; they do not stop work on later milestones.

| # | Milestone | Exit test |
|---|---|---|
| 1 | Audit | Feature check passes; reference hashes unchanged |
| 2 | Bootable image | Boots; Ethernet, USB, storage and temperatures pass; three clean reboots |
| 3 | Acceleration | Real NPU inference, hardware decode and encode, limits documented |
| 4 | Core | Services, storage, network and monitoring through the authenticated API |
| 5 | Dashboard | Real data on every page, offline, at 390 px and 1440 px |
| 6 | Applications | Each app passes install, start, reboot, update and remove |
| 7 | Optimization | A/B/C comparison on the same board and card |
| 8 | Release | Update and rollback proven, two builds match, definition of done checked |

Rules: two failed attempts at the same cause, then use the documented fallback. A blocked item is recorded with its reason and does not hold up its milestone.

Current progress is in [STATUS.md](STATUS.md).
