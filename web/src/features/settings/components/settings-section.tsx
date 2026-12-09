import type { ReactNode } from "react";
import { Card } from "../../../components/ui/card.tsx";

export const sections = [
	{ no: "01", id: "connection", title: "Connection", kind: "connection" },
	{ no: "02", id: "appearance", title: "Appearance", kind: "appearance" },
	{ no: "03", id: "profile-heading", title: "Profile", kind: "profile" },
	{ no: "04", id: "connect-agent", title: "Connect agent", kind: "pairing" },
	{ no: "05", id: "email-heading", title: "Email address", kind: "email" },
	{ no: "06", id: "password-heading", title: "Password", kind: "password" },
	{ no: "07", id: "device-list", title: "Device sessions", kind: "devices" },
	{
		no: "08",
		id: "delete-account-heading",
		title: "Delete account",
		kind: "deletion",
	},
	{ no: "09", id: "invites-heading", title: "Invites", kind: "invites" },
	{ no: "10", id: "git-keys-heading", title: "Git keys", kind: "gitKeys" },
] as const;
export function SettingsSection({
	section,
	children,
}: {
	section: (typeof sections)[number];
	children: ReactNode;
}) {
	return (
		<Card asChild>
			<section
				className={`settings-section settings-${section.kind}`}
				aria-labelledby={section.id}
			>
				<h2 id={section.id}>
					{section.no} / {section.title}
				</h2>
				{children}
			</section>
		</Card>
	);
}
