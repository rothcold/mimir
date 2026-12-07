import { Alert } from "../../../components/ui/alert.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { useEffect, useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { InviteList } from "../../../lib/workspace/onboarding.ts";
import { failure } from "../../../utils/report.ts";

export function InviteSettings({ server }: { server: WorkspaceClient }) {
	const [list, setList] = useState<InviteList>();
	const [created, setCreated] = useState<string>();
	const [copied, setCopied] = useState(false);
	const [error, setError] = useState("");
	const { busy, submit } = useSubmit(setError);
	useEffect(() => {
		let active = true;
		void server.call("invites", {}).then(
			(value) => {
				if (active) setList(value);
			},
			(e) => {
				if (active) setError(failure(e));
			},
		);
		return () => {
			active = false;
		};
	}, [server]);
	const link = created && `${location.origin}/#invite=${created}`;
	return (
		<>
			<p>
				Each invite lets one person create an account. It works once and expires
				after 14 days. Unused invites you revoke, or that expire, can be
				replaced.
			</p>
			{list && (
				<p>
					<strong>{list.available}</strong> of {list.allowance} invites
					available.
				</p>
			)}
			{link && (
				<div className="invite-created">
					<Label className="gate-field" htmlFor="invite-link">
						Invite link
						<Input id="invite-link" readOnly value={link} />
					</Label>
					<p>
						Code <strong>{created}</strong>. Copy it now: it is shown only once.
					</p>
					<div className="settings-actions">
						<Button
							variant="outline"
							type="button"
							onClick={() =>
								void navigator.clipboard.writeText(link).then(
									() => setCopied(true),
									() => setError("Copy failed. Select the link and copy it."),
								)
							}
						>
							{copied ? "Copied" : "Copy link"}
						</Button>
					</div>
				</div>
			)}
			{error && <Alert className="password-error">{error}</Alert>}
			<form
				method="post"
				className="settings-actions"
				onSubmit={submit(async () => {
					const { code, invite } = await server.call("invite_create", {});
					setCopied(false);
					setCreated(code);
					setList(
						(value) =>
							value && {
								...value,
								available: value.available - 1,
								invites: [invite, ...value.invites],
							},
					);
				})}
			>
				<Button type="submit" disabled={busy || !list || list.available < 1}>
					Create invite
				</Button>
			</form>
			{list && list.invites.length > 0 && (
				<ul className="items">
					{list.invites.map(({ id, hint, expires_at, redeemed_at }) => (
						<li key={id} className="device-row">
							<div>
								<p>Invite …{hint}</p>
								<small>
									{redeemed_at == null
										? `Unused · Expires ${new Date(expires_at * 1000).toLocaleString()}`
										: `Used ${new Date(redeemed_at * 1000).toLocaleString()}`}
								</small>
							</div>
							{redeemed_at == null && (
								<form
									method="post"
									onSubmit={submit(async () => {
										setList(await server.call("invite_revoke", { id }));
									})}
								>
									<Button
										variant="destructive"
										type="submit"
										disabled={busy}
										className="danger-action"
										aria-label={`Revoke invite ending ${hint}`}
									>
										Revoke
									</Button>
								</form>
							)}
						</li>
					))}
				</ul>
			)}
		</>
	);
}
