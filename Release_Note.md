# Release Notes - Mint Agent v1.18.2

## Sidebar Projects Auto-Ordering (Web & Desktop)
- **Move Active Chatted Project to Top (`src/renderer/shared/utils/sidebarProjects.ts`, `DashboardSidebar.tsx`)**:
  - Automatically promotes a project to the top of the **Projects** list in the sidebar when you start chatting (sending a message) in either a new or existing session within that project, and persists the order in `localStorage` (`mint_project_order`).
  - Clicking/browsing sessions without sending a message no longer shifts project positions unexpectedly, and manual drag-to-reorder remains supported.
  - Added fallback sorting by most recent session timestamp (`updatedAt` / `createdAt`) before alphabetical name ordering.

## Image Preview & Tool Panel Drag-and-Drop (Web & Desktop)
- **Preview Workspace Images Without Preloaded URL (`ArtifactPreviewPanel.tsx`)**: Fixed `"No image preview URL is available"` when clicking image filenames in `Viewed` or `Explored` activity items by loading the image via `runtimePlatform.readWorkspaceImage(filePath, sourceWorkspace)`.
- **Relative Path Resolution for Activity & Directory Items (`workspaceDrag.ts`, `AgentActivityTable.tsx`)**: Extracted `resolveWorkspaceRelativePath` to convert both `~/`-prefixed and full absolute paths inside the active workspace into relative paths, fixing `"workspace path must be relative"` when opening images from `Explored` directory listings.
- **Enable Tool Panel File Drop on Web UI (`MintDashboard.tsx`)**: Enabled `onDropWorkspaceFile` on `ToolSurfacePage` for Web UI (matching Desktop UI) so workspace files can be dragged directly into the side Tool Panel.
- **Fix Dragging `ViewedImages` Thumbnails (`ViewedImages.tsx`, `ChatMessageItem.tsx`, `ChatPanel.tsx`, `AgentActivityTable.tsx`)**: Passed `workspacePath` (`root`) and normalized paths via `resolveWorkspaceRelativePath` in `handleDragStart`, resolving `"This file is outside its source workspace."` when dragging image thumbnails into the Tool Panel.

## Version Bump to `v1.18.2` (Workspace-Wide)
- Updated all workspace and app manifests from `1.18.1` to `1.18.2` across `Cargo.toml`, `Cargo.lock`, `package.json`, `package-lock.json`, `src-tauri/tauri.conf.json`, `apps/mint-companion/package.json`, `apps/mint-companion/src-tauri/tauri.conf.json`, `BUILD_AND_RELEASE.md`, and CLI TUI labels (`crates/mint-cli/src/onboard/wizard.rs`, `crates/mint-cli/src/setup.rs`).
