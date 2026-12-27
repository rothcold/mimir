import { Label } from "../../../components/ui/label.tsx";
import {
	Avatar,
	AvatarImage,
	AvatarFallback,
} from "../../../components/ui/avatar.tsx";
import { Select } from "../../../components/ui/select.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useRef, useState } from "react";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Identity, Profile } from "../../../lib/workspace/models.ts";
import { useMedia } from "../../media/index.ts";

type Role = "owner" | "agent";
const label = { owner: "Owner", agent: "Agent" };
export const fallbackName = { owner: "You", agent: "Hermes" };

export function IdentityAvatar({
	identity,
	id,
	base,
}: {
	identity: Role;
	id?: string | null;
	base: WorkspaceClient;
}) {
	const src = useMedia(base, id, "image");
	const owner = identity === "owner";
	const icon = owner ? "owner" : "hermes";
	return (
		<Avatar className={`avatar ${owner ? "owner-avatar" : "hermes-avatar"}`}>
			{src && <AvatarImage src={src} alt="" />}
			<AvatarFallback>
				<WorkspaceIcon name={icon} />
			</AvatarFallback>
		</Avatar>
	);
}

function ProfileIdentity({
	identity,
	role,
	base,
	busy,
	save,
}: {
	identity: Identity;
	role: Role;
	base: WorkspaceClient;
	busy: boolean;
	save: (value: Partial<Identity> | File) => void;
}) {
	const [name, setName] = useState(identity.name);
	const picker = useRef<HTMLInputElement>(null);
	return (
		<Card className="profile-identity">
			<div className="profile-avatar">
				<IdentityAvatar identity={role} id={identity.avatar} base={base} />
				<Input
					ref={picker}
					type="file"
					aria-label={`${label[role]} avatar image`}
					hidden
					accept="image/png,image/jpeg,image/gif,image/webp"
					disabled={busy}
					onChange={(event) => {
						const file = event.currentTarget.files?.[0];
						if (file) save(file);
						event.currentTarget.value = "";
					}}
				/>
				<Button
					variant="outline"
					type="button"
					aria-label={`Upload ${label[role]} avatar`}
					disabled={busy}
					onClick={() => picker.current?.click()}
				>
					Upload avatar
				</Button>
				{identity.avatar && (
					<Button
						variant="ghost"
						type="button"
						aria-label={`Remove ${label[role]} avatar`}
						disabled={busy}
						onClick={() => save({ avatar: null })}
					>
						Remove avatar
					</Button>
				)}
			</div>
			<form
				method="post"
				onSubmit={(event) => {
					event.preventDefault();
					save({ name });
				}}
			>
				<Label htmlFor={`${role}-profile-name`}>{label[role]} name</Label>
				<div className="profile-input-row">
					<Input
						id={`${role}-profile-name`}
						placeholder={fallbackName[role]}
						value={name}
						disabled={busy}
						onChange={(event) => setName(event.currentTarget.value)}
					/>
					<Button
						variant="outline"
						type="submit"
						aria-label={`Save ${label[role]} name`}
						disabled={busy || name === identity.name || [...name].length > 80}
					>
						Save
					</Button>
				</div>
			</form>
		</Card>
	);
}
function BackendProfileForm({
	backends,
	selected,
	select,
	busy,
	status,
	sync,
}: {
	backends: Profile["backends"];
	selected: string;
	select: (id: string) => void;
	busy: boolean;
	status: string;
	sync: () => void;
}) {
	return (
		<form
			className="profile-backend"
			method="post"
			onSubmit={(event) => {
				event.preventDefault();
				sync();
			}}
		>
			<Label htmlFor="profile-backend">Backend profile</Label>
			<div className="profile-input-row">
				<Select
					id="profile-backend"
					value={selected}
					onValueChange={select}
					disabled={busy || !backends.length}
					placeholder="No backend profile yet"
					options={backends.map((item) => ({
						value: item.id,
						label: `${item.name || item.kind} (${item.id})`,
					}))}
				/>
				<Button variant="outline" type="submit" disabled={busy}>
					Sync from backend
				</Button>
			</div>
			{status && (
				<p className="profile-status" role="status">
					{status}
				</p>
			)}
		</form>
	);
}

export function ProfileSettings({
	profile,
	base,
	server,
	onProfile,
	report,
}: {
	profile: Profile | undefined;
	base: WorkspaceClient;
	server: WorkspaceClient;
	onProfile: (profile: Profile) => void;
	report: (message: string) => void;
}) {
	const [backend, setBackend] = useState("");
	const [busy, setBusy] = useState(false);
	const [status, setStatus] = useState("");
	async function perform(action: () => Promise<Profile>) {
		if (busy) return;
		setBusy(true);
		setStatus("");
		report("");
		try {
			onProfile(await action());
		} catch (error) {
			report(
				error instanceof Error ? error.message : "Profile request failed.",
			);
		} finally {
			setBusy(false);
		}
	}
	const selected =
		profile?.backends.find((item) => item.id === backend)?.id ??
		profile?.backends[0]?.id ??
		"";
	function sync() {
		void perform(async () => {
			const target = selected ? { backend: selected } : {};
			const synced = await server.profile(
				(await server.call("sync_profile", target)).profile,
			);
			setStatus(
				synced.sync?.refresh === "refreshed"
					? "Updated from the backend."
					: "Updated from the last saved backend profile.",
			);
			return synced;
		});
	}
	return (
		<>
			{profile ? (
				<>
					{(server.multiAgent
						? (["owner"] as const)
						: (["owner", "agent"] as const)
					).map((role) => (
						<ProfileIdentity
							key={`${role}:${profile[role].name}`}
							identity={profile[role]}
							role={role}
							base={base}
							busy={busy}
							save={(value) =>
								void perform(() => server.updateIdentity(role, value))
							}
						/>
					))}
					{!server.multiAgent && (
						<BackendProfileForm
							backends={profile.backends}
							selected={selected}
							select={setBackend}
							busy={busy}
							status={status}
							sync={sync}
						/>
					)}
				</>
			) : (
				<p className="hint">Loading profile…</p>
			)}
		</>
	);
}
