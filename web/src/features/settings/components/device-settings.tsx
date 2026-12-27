import { Button } from "../../../components/ui/button.tsx";
import { sections, SettingsSection } from "./settings-section.tsx";
import { type ReactNode, useEffect, useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { Device, WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { AccountEmail } from "../../../lib/workspace/onboarding.ts";
import { failure, type Report } from "../../../utils/report.ts";
import { HermesConnectionSettings } from "../../agent-pairing/index.ts";
import { GitKeySettings } from "../../knowledge/index.ts";
import { AppearanceSettings } from "./appearance-settings.tsx";
import { EmailSettings } from "./email-settings.tsx";
import { PasswordSettings } from "./password-settings.tsx";
import { DeleteAccountSettings } from "./delete-account-settings.tsx";
import { InviteSettings } from "./invite-settings.tsx";

import { LegalLinks } from "../../../components/legal-links.tsx";

type Devices = { current: string; devices: Device[] };

export function DeviceSettings({
	server,
	report,
	logout,
	changeServer,
	account,
	updateAccount,
	children,
}: {
	server: WorkspaceClient;
	report: Report;
	logout: Report;
	changeServer?: () => void;
	account?: AccountEmail;
	updateAccount: (account: AccountEmail) => void;
	children: ReactNode;
}) {
	const [devices, setDevices] = useState<Devices>();
	const { busy, submit } = useSubmit(report);
	const pairingOrigin = !server.multiAgent && server.pairingOrigin;
	const hasPassword =
		!server.supportsAccountMetadata || account?.has_password === true;
	const passwordChange =
		server.selection.official &&
		(hasPassword
			? server.supports("change_password_v1")
			: account !== undefined && server.supports("set_password_v1"));
	const deletion =
		server.selection.official &&
		server.supportsAccountMetadata &&
		account !== undefined &&
		server.supports("delete_account_v1");
	useEffect(() => {
		let active = true;
		void server.devices().then(
			(list) => {
				if (active) setDevices(list);
			},
			(e) => {
				if (active) report(failure(e));
			},
		);
		return () => {
			active = false;
		};
	}, [server, report]);
	const content = {
		connection: connection(),
		appearance: <AppearanceSettings />,
		profile: children,
		pairing: pairingOrigin && (
			<HermesConnectionSettings origin={pairingOrigin} server={server} />
		),
		email: account && (
			<EmailSettings
				server={server}
				account={account}
				onAccount={updateAccount}
			/>
		),
		password: passwordChange && (
			<PasswordSettings
				server={server}
				hasPassword={hasPassword}
				signedOut={logout}
				passwordSet={() =>
					account && updateAccount({ ...account, has_password: true })
				}
			/>
		),
		devices: deviceList(),
		deletion: deletion && (
			<DeleteAccountSettings
				server={server}
				hasPassword={hasPassword}
				signedOut={logout}
			/>
		),
		invites: server.supportsInvites && <InviteSettings server={server} />,
		gitKeys: server.supportsKnowledge && <GitKeySettings server={server} />,
	};
	const visible = sections.filter(
		({ kind }) => kind === "devices" || content[kind],
	);
	return (
		<section className="pane settings-pane">
			<div className="pane-head">
				<p className="eyebrow">Workspace / Configuration</p>
				<h1>Settings</h1>
			</div>
			<div className="pane-scroll">
				<nav className="settings-index" aria-label="Settings sections">
					<p className="eyebrow">Section index</p>
					{visible.map(({ id, no, title }) => (
						<Button
							variant="outline"
							key={id}
							type="button"
							onClick={() =>
								document.getElementById(id)?.scrollIntoView({ block: "start" })
							}
						>
							<small>{no}</small>
							{title}
						</Button>
					))}
				</nav>
				{visible.map((section) => (
					<SettingsSection key={section.id} section={section}>
						{content[section.kind]}
					</SettingsSection>
				))}
				{server.selection.official && <LegalLinks />}
			</div>
		</section>
	);
	function connection() {
		return (
			<>
				<p>
					Connected to <strong>{server.selection.backend.label}</strong>
				</p>
				<div className="settings-actions">
					{changeServer && (
						<Button
							variant="ghost"
							type="button"
							onClick={changeServer}
							disabled={busy}
						>
							Change server
						</Button>
					)}
					<form
						method="post"
						onSubmit={submit(async () => {
							await server.call("logout", {});
							await server.forget().catch(() => {});
							logout("");
						})}
					>
						<Button variant="outline" type="submit" disabled={busy}>
							Sign out this device
						</Button>
					</form>
				</div>
			</>
		);
	}
	function deviceList() {
		return (
			devices && (
				<ul className="items">
					{devices.devices.map(
						({ id, name, created_at, expires_at, kind, last_active_at }) => (
							<li key={id} className="device-row">
								<div>
									<p>
										{name}
										{id === devices.current ? " (this device)" : ""}
									</p>
									{kind && (
										<p>
											<small>
												{kind === "browser" ? "Web browser" : "Native app"} ·
												Last active{" "}
												{last_active_at == null
													? "unknown"
													: new Date(last_active_at * 1000).toLocaleString()}
											</small>
										</p>
									)}
									<small>
										Signed in {new Date(created_at * 1000).toLocaleString()} ·
										Expires {new Date(expires_at * 1000).toLocaleString()}
									</small>
								</div>
								{id !== devices.current && (
									<form
										method="post"
										onSubmit={submit(async () => {
											await server.call("revoke_device", { id });
											setDevices(
												(list) =>
													list && {
														...list,
														devices: list.devices.filter(
															(device) => device.id !== id,
														),
													},
											);
										})}
									>
										<Button
											variant="destructive"
											type="submit"
											disabled={busy}
											className="danger-action"
											aria-label={`Revoke ${name}`}
										>
											Revoke
										</Button>
									</form>
								)}
							</li>
						),
					)}
				</ul>
			)
		);
	}
}
