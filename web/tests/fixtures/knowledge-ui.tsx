import { createRoot } from "react-dom/client";
import {
	PairingApproval,
	PairingManagement,
} from "../../src/features/agent-pairing/index.ts";
import { GitKeySettings } from "../../src/features/knowledge/index.ts";
import { NoiseError } from "../../src/lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../src/lib/workspace/client.ts";
import { KnowledgePage } from "../../src/pages/knowledge-page.tsx";
import "../../src/assets/app.css";

// This fixture isolates knowledge UI transitions with synthetic receipts shaped like
// server/noise-protocol/vectors/host-knowledge-v1.json. It is not a Noise or server test.
const global = "00000000-0000-4000-8000-0000000000a1";
const bound = "00000000-0000-4000-8000-0000000000a2";
const old = "00000000-0000-4000-8000-0000000000a3";
const c1 = "1111111111111111111111111111111111111111";
const c2 = "2222222222222222222222222222222222222222";
const c3 = "3333333333333333333333333333333333333333";
const c4 = "4444444444444444444444444444444444444444";
// main after another device published while a conflict file was open.
const c7 = "7777777777777777777777777777777777777777";
const clone = (id: string) => `ssh://git@git.example.test:2222/${id}.git`;
const library = (
	id: string,
	kind: "global" | "agent",
	name: string,
	isBound: boolean,
	head: string | null,
) => ({
	id,
	kind,
	name,
	bound: isBound,
	head,
	updated_at: head ? 1800000100 : null,
	clone_url: clone(id),
});
const texts: Record<string, string> = {
	"work/README.md":
		"# Release work\n\nRelease work starts here. Run the\nchecklist before you tag anything.\n\n## Gate\n- Run the regression suite.\n- Staging must pass.\n",
	"archive/README.md": "# 2025 notes\n\nArchived release notes.\n",
};
// An 18-line file: both sides change line 5; only the Agent also changes line 10.
const debugLines = (line5: string, line10: string) => {
	const lines = Array.from({ length: 18 }, (_, index) => `Line ${index + 1}`);
	lines[4] = line5;
	lines[9] = line10;
	return `${lines.join("\n")}\n`;
};
const conflictTexts: Record<string, string> = {
	[c1]: debugLines("Cache key: v1", "Owner: release"),
	[c2]: debugLines("Cache key: v1 in staging", "Owner: release"),
	[c3]: debugLines("Cache key: versioned", "Owner: platform team"),
	[c7]: debugLines("Cache key: v2 in staging", "Owner: release"),
};
/** What the server builds from region choices: line 10 is the Agent's clean change. */
const regionsText = (choice: string) =>
	debugLines(
		choice === "current" ? "Cache key: v1 in staging" : "Cache key: versioned",
		"Owner: platform team",
	);
const previewCommits = [
	"5555555555555555555555555555555555555555",
	"6666666666666666666666666666666666666666",
];
type QuotaError = {
	type:
		| "knowledge_search"
		| "knowledge_read"
		| "knowledge_save"
		| "knowledge_import_confirm"
		| "knowledge_add_key";
	code: "limit" | "rate_limited";
};
const fixture = {
	calls: [] as { type: string; fields: object }[],
	nextQuotaError: undefined as QuotaError | undefined,
	drafts: new Map<string, Record<string, unknown>>(),
	current: c2,
	previews: 0,
	failPublish: false,
	keys: [
		{
			id: "00000000-0000-4000-8000-0000000000b1",
			algorithm: "ssh-ed25519",
			fingerprint: "SHA256:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
			comment: "synthetic@example.invalid",
			added_at: 1800000000,
		},
	],
	key: "registered" as "none" | "waiting" | "registered" | "failed",
	access: true,
	dropSave: false,
	readback: undefined as Promise<string> | undefined,
};
Object.assign(window, { knowledgeFixture: fixture });
const page = <T,>(items: T[]) => ({ items, next: null });
/** Like the server, region choices and edited text expire when main moves. */
function draft(path: string) {
	const saved = fixture.drafts.get(path);
	if (!saved) return null;
	const { current, ...rest } = saved;
	return current === undefined || current === fixture.current ? rest : null;
}

async function knowledge(type: string, fields: Record<string, unknown>) {
	fixture.calls.push({ type, fields });
	await new Promise((resolve) => setTimeout(resolve, 30));
	const quotaError = fixture.nextQuotaError;
	if (quotaError?.type === type) {
		fixture.nextQuotaError = undefined;
		throw new NoiseError(
			quotaError.code,
			quotaError.code === "limit"
				? "Workspace limit exceeded"
				: "Try again later",
		);
	}
	switch (type) {
		case "knowledge_libraries":
			return {
				type,
				libraries: [
					library(global, "global", "Global", false, c1),
					library(bound, "agent", "Hermes · atlas-test", true, null),
					library(old, "agent", "Hermes · old-laptop", false, c1),
				],
			};
		case "knowledge_pending":
			return {
				type,
				page: page([
					{
						id: "proposal-1",
						library: global,
						kind: "proposal",
						state: "baseline_changed",
						origin: { kind: "agent", name: "Hermes · atlas-test" },
						paths: 2,
						created_at: 1800000200,
					},
					{
						id: "conflict-1",
						library: old,
						kind: "conflict",
						state: "open",
						origin: { kind: "agent", name: null },
						paths: 2,
						created_at: 1800000300,
					},
					{
						id: "proposal-empty",
						library: global,
						kind: "proposal",
						state: "open",
						origin: { kind: "agent", name: "Hermes · first-notes" },
						paths: 2,
						created_at: 1800000400,
					},
				]),
			};
		case "knowledge_list": {
			const path = fields.path as string;
			const items: { path: string; kind: string; size: number | null }[] =
				path === ""
					? [
							{ path: "archive", kind: "directory", size: null },
							{ path: "work", kind: "directory", size: null },
						]
					: [{ path: `${path}/README.md`, kind: "file", size: 120 }];
			const head = fields.library === bound ? null : c1;
			return {
				type: "knowledge_entries",
				library: fields.library,
				commit: head,
				path,
				page: page(items),
			};
		}
		case "knowledge_read": {
			const commit = fields.commit as string | undefined;
			if (
				commit === c2 &&
				fixture.readback &&
				fields.path === "work/README.md"
			) {
				return file(fields, await fixture.readback, commit);
			}
			if (commit && conflictTexts[commit])
				return file(fields, conflictTexts[commit], commit);
			const text = texts[fields.path as string];
			if (text === undefined) throw new Error("missing");
			return file(fields, text, c1);
		}
		case "knowledge_search":
			return {
				type,
				page: page([
					{
						library: global,
						path: "work/README.md",
						commit: c1,
						line: null,
						snippet: null,
					},
					{
						library: global,
						path: "work/README.md",
						commit: c1,
						line: 7,
						snippet: "Run the regression suite.",
					},
				]),
			};
		case "knowledge_log":
			return {
				type,
				library: fields.library,
				page: page([
					{
						id: c1,
						parents: ["0000000000000000000000000000000000000001"],
						author: "Display Only",
						pusher: { kind: "user", name: null },
						message: "Add release gate",
						committed_at: 1800000100,
					},
					{
						id: "0000000000000000000000000000000000000001",
						parents: [],
						author: "Imported",
						pusher: null,
						message: "Import 14 files",
						committed_at: 1800000000,
					},
				]),
			};
		case "knowledge_diff":
			if (fields.path === "b.md")
				return {
					type,
					...fields,
					hunks: [
						{
							base: { start: 1, count: 1 },
							head: { start: 1, count: 1 },
							lines: [
								{ kind: "removed", text: "Agent notes" },
								{ kind: "added", text: "Agent notes, revised by the Agent" },
							],
						},
					],
				};
			return {
				type,
				...fields,
				hunks: [
					{
						base: { start: 6, count: 2 },
						head: { start: 6, count: 2 },
						lines: [
							{ kind: "context", text: "## Gate" },
							{ kind: "removed", text: "- Staging must pass." },
							{ kind: "added", text: "- Staging must pass for 48 hours." },
						],
					},
				],
			};
		case "knowledge_changes":
			if (previewCommits.includes(fields.head as string))
				return {
					type,
					...fields,
					page: page([
						{ path: "notes/debug.md", change: "modified", previous: null },
						{ path: "notes/cache.md", change: "added", previous: null },
						{ path: "b.md", change: "modified", previous: null },
					]),
				};
			return {
				type,
				...fields,
				page: page([
					{
						path: "work/README.md",
						change: fields.base === "" ? "added" : "modified",
						previous: null,
					},
					{ path: "runbooks/oncall.md", change: "added", previous: null },
				]),
			};
		case "knowledge_save": {
			if (fixture.dropSave) {
				fixture.dropSave = false;
				throw new Error("Synthetic lost receipt.");
			}
			const [edit] = fields.changes as { content?: { text?: string } }[];
			fixture.readback ??= Promise.resolve(edit.content?.text ?? "Staged text");
			return { type: "knowledge_saved", library: fields.library, commit: c2 };
		}
		case "knowledge_import_preview":
			return {
				type,
				preview: "preview-1",
				library: fields.library,
				base: c1,
				files: 2,
				skipped: 3,
				page: {
					items: [
						{ path: "work/README.md", action: "add", rule: null },
						{
							path: "archive/README.md",
							action: "add",
							rule: "unresolved_link",
						},
						{ path: "photo.jpg", action: "skip", rule: "binary" },
						{ path: "empty", action: "skip", rule: "empty_directory" },
						{ path: "README.md", action: "skip", rule: "collision" },
					],
					next: "cursor-1",
				},
			};
		case "knowledge_import_entries":
			return {
				type,
				preview: "preview-1",
				page: page([{ path: "run.sh", action: "skip", rule: "mode" }]),
			};
		case "knowledge_import_confirm":
			return { type: "knowledge_saved", library: global, commit: c2 };
		case "knowledge_proposal":
			if (fields.id === "proposal-empty")
				return {
					type,
					id: fields.id,
					library: global,
					origin: { kind: "agent", name: "Hermes · first-notes" },
					proposal: c3,
					current: "",
					result: c3,
					baseline_changed: false,
					created_at: 1800000400,
				};
			return {
				type,
				id: fields.id,
				library: global,
				origin: { kind: "agent", name: "Hermes · atlas-test" },
				proposal: c3,
				current: c2,
				result: c4,
				baseline_changed: true,
				created_at: 1800000200,
			};
		case "knowledge_decide_proposal":
			return {
				type: "knowledge_saved",
				library: global,
				commit: fields.id === "proposal-empty" ? c3 : c4,
			};
		case "knowledge_conflict":
			return {
				type,
				id: fields.id,
				library: old,
				base: c1,
				current: fixture.current,
				candidate: c3,
				files: [
					{
						path: "notes/debug.md",
						kind: "content",
						resolved: draft("notes/debug.md") !== null,
					},
					{
						path: "notes/cache.md",
						kind: "delete_modify",
						resolved: draft("notes/cache.md") !== null,
					},
				],
			};
		case "knowledge_conflict_file":
			return {
				type,
				id: fields.id,
				path: fields.path,
				kind: fields.path === "notes/cache.md" ? "delete_modify" : "content",
				current: fixture.current,
				// Exact three-way regions: only line 5 conflicts; line 10 merges cleanly.
				regions:
					fields.path === "notes/cache.md"
						? []
						: [
								{
									base: { start: 5, count: 1 },
									current: { start: 5, count: 1 },
									candidate: { start: 5, count: 1 },
								},
							],
				draft: draft(fields.path as string),
			};
		case "knowledge_resolve_file": {
			if (fields.current !== fixture.current)
				throw new NoiseError(
					"conflict",
					"The library changed; review this file again",
				);
			const resolution = fields.resolution as {
				type: string;
				choices?: string[];
			};
			if (resolution.type === "regions") {
				const text = regionsText(resolution.choices?.[0] ?? "");
				fixture.drafts.set(fields.path as string, {
					type: "regions",
					choices: resolution.choices,
					size: text.length,
					text,
					download: null,
					current: fields.current,
				});
			} else
				fixture.drafts.set(fields.path as string, {
					type: resolution.type,
					...(resolution.type === "content" && { current: fields.current }),
				});
			return { type: "ok" };
		}
		case "knowledge_conflict_preview":
			// A draft saved on an older main expired: the server asks for a new review.
			if ([...fixture.drafts.keys()].some((path) => draft(path) === null))
				throw new NoiseError(
					"conflict",
					"The library changed; review this file again",
				);
			return {
				type,
				id: fields.id,
				library: old,
				current: fixture.current,
				candidate: c3,
				preview: previewCommits[Math.min(fixture.previews++, 1)],
			};
		case "knowledge_publish_resolution":
			if (fixture.failPublish) {
				fixture.failPublish = false;
				throw new NoiseError(
					"conflict",
					"The library or a resolution changed; review the result again",
				);
			}
			return { type: "knowledge_saved", library: old, commit: c4 };
		case "knowledge_keys":
			return {
				type,
				keys: fixture.keys,
				host_keys: [
					{
						algorithm: "ssh-ed25519",
						fingerprint: "SHA256:BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB",
					},
				],
			};
		case "knowledge_add_key": {
			const key = {
				id: crypto.randomUUID(),
				algorithm: String(fields.public_key).split(" ")[0],
				fingerprint: "SHA256:CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC",
				comment: String(fields.public_key).split(" ")[2] ?? "",
				added_at: 1800000500,
			};
			fixture.keys.push(key);
			return { type: "knowledge_key_added", key };
		}
		case "knowledge_remove_key":
			fixture.keys = fixture.keys.filter((key) => key.id !== fields.id);
			return { type: "ok" };
		case "knowledge_pair_libraries":
			return {
				type,
				user_code: fields.user_code,
				libraries: [
					library(bound, "agent", "Hermes · atlas-test", true, c1),
					library(old, "agent", "Hermes · old-laptop", false, null),
				],
			};
		case "knowledge_agent":
			return {
				type,
				generation: "fixture-management-generation",
				access: fixture.access,
				library: bound,
				key: fixture.key,
				updated_at: 1800000600,
			};
		case "knowledge_regenerate_agent_key":
			fixture.key = "waiting";
			return { type: "ok" };
		case "knowledge_set_agent_access":
			fixture.access = Boolean(fields.enabled);
			return { type: "ok" };
		default:
			return { type: "ok" };
	}
}
function file(fields: Record<string, unknown>, text: string, commit: string) {
	return {
		type: "knowledge_file",
		library: fields.library,
		path: fields.path,
		commit,
		size: text.length,
		text,
		download: null,
		references: [],
	};
}

const server = {
	key: "fixture",
	deviceId: "fixture-device",
	signal: new AbortController().signal,
	selection: { official: true },
	supportsKnowledge: true,
	supports: () => true,
	knowledge,
	async knowledgeUpload(library: string, purpose: string, file: File) {
		fixture.calls.push({
			type: "knowledge_upload",
			fields: { library, purpose, filename: file.name, size: file.size },
		});
		return {
			id:
				purpose === "attachment"
					? "00000000-0000-4000-8000-0000000000c1"
					: `upload-${fixture.calls.length}`,
			filename: file.name,
			mime: file.type,
			kind:
				purpose === "attachment" && file.type.startsWith("image/")
					? "image"
					: "file",
			size: file.size,
		};
	},
	async call(name: string, fields: { user_code: string }) {
		fixture.calls.push({ type: name, fields });
		if (name === "agent_pair_preview")
			return {
				instance_name: "studio-mac",
				workspace: "Fixture owner",
				platform: "hermes",
				user_code: fields.user_code,
				expires_at: Math.floor(Date.now() / 1000) + 600,
				generation: "fixture-generation",
				replacing: true,
			};
		if (name === "agent_pair_progress") return { status: "waiting" };
		if (name === "agent_connection")
			return {
				bound: true,
				generation: "fixture-grant",
				instance_name: "Hermes · atlas-test",
				last_seen: 1800000100,
				presence: "connected",
				source_ip: "192.0.2.2",
			};
		return { type: "ok" };
	},
} as unknown as WorkspaceClient;

const view = new URLSearchParams(location.search).get("view");
function Fixture() {
	if (view === "keys")
		return (
			<main className="gate-main">
				<section
					className="settings-section"
					aria-labelledby="git-keys-heading"
				>
					<h2 id="git-keys-heading">10 / Git keys</h2>
					<GitKeySettings server={server} />
				</section>
			</main>
		);
	if (view === "pair")
		return (
			<main className="gate-main">
				<section id="gate" className="pairing-gate">
					<PairingApproval
						server={server}
						code="ABCD-WXYZ"
						expires={Math.floor(Date.now() / 1000) + 600}
						manage={() => {}}
						firstTask={() => {}}
					/>
				</section>
			</main>
		);
	if (view === "agent")
		return (
			<main className="gate-main">
				<section id="gate" className="pairing-gate">
					<PairingManagement server={server} beginPairing={() => {}} />
				</section>
			</main>
		);
	return (
		<main className="workspace-main">
			<div id="workspace" data-global-view="true">
				<KnowledgePage server={server} />
			</div>
		</main>
	);
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing fixture element");
createRoot(root).render(<Fixture />);
