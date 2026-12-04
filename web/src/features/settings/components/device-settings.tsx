import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { type ReactNode, useEffect, useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { Device, WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { AccountEmail } from "../../../lib/workspace/onboarding.ts";
import { failure, type Report } from "../../../utils/report.ts";
import { PairingInstruction } from "../../agent-pairing/index.ts";
import { AppearanceSettings } from "./appearance-settings.tsx";
import { EmailSettings } from "./email-settings.tsx";
import { PasswordSettings } from "./password-settings.tsx";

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
	const pairingOrigin = server.pairingOrigin;
	const passwordChange =
		server.selection.official &&
		server.supports("change_password_v1") &&
		(!server.supportsAccountMetadata || account?.has_password === true);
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
	return (
		<section className="pane settings-pane">
			<div className="pane-head">
				<p className="eyebrow">Workspace / Configuration</p>
				<h1>Settings</h1>
			</div>
			<div className="pane-scroll">
				<nav className="settings-index" aria-label="Settings sections">
					<p className="eyebrow">Section index</p>
					{[
						["connection", "Connection"],
						["appearance", "Appearance"],
						["profile-heading", "Profile"],
						...(pairingOrigin ? [["connect-agent", "Connect agent"]] : []),
						...(account ? [["email-heading", "Email address"]] : []),
						...(passwordChange ? [["password-heading", "Password"]] : []),
						["device-list", "Device sessions"],
					].map(([id, name], i) => (
						<Button
							variant="outline"
							key={id}
							type="button"
							onClick={() =>
								document.getElementById(id)?.scrollIntoView({ block: "start" })
							}
						>
							<small>0{i + 1}</small>
							{name}
						</Button>
					))}
				</nav>
				<Card className="settings-connection" id="connection">
					<p className="eyebrow">01 / Connection</p>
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
				</Card>
				<AppearanceSettings />
				{children}
				{pairingOrigin && (
					<section
						className="settings-pairing"
						id="connect-agent"
						aria-label="Connect agent"
					>
						<PairingInstruction origin={pairingOrigin} server={server} />
					</section>
				)}
				{account && (
					<EmailSettings
						server={server}
						account={account}
						onAccount={updateAccount}
					/>
				)}
				{passwordChange && (
					<PasswordSettings server={server} signedOut={logout} />
				)}
				<h2 id="device-list">Device sessions</h2>
				{devices && (
					<ul className="items">
						{devices.devices.map(({ id, name, created_at, expires_at }) => (
							<li key={id} className="device-row">
								<div>
									<p>
										{name}
										{id === devices.current ? " (this device)" : ""}
									</p>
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
						))}
					</ul>
				)}
			</div>
		</section>
	);
}
