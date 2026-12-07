export const hostedRegistration = "hosted_registration_v1";
export const hostedEmailOnly = "hosted_email_only_v1";
export const passwordRecovery = "password_recovery_v1";
export const hostedAccountMetadata = "hosted_account_metadata_v1";
export const hostedInvites = "hosted_invites_v1";

export type EmailChallenge = {
	challenge: string;
	expires_at: number;
	resend_at: number;
	delivery_accepted: boolean;
};

export type GitHubProof = {
	proof: string;
	needs_username: boolean;
	expires_at: number;
};

export type AccountEmail = { email: string | null; has_password: boolean };

export type RecoveryChallenge = Omit<EmailChallenge, "delivery_accepted">;

type Empty = Record<string, never>;
type Code = { challenge: string; code: string };
export type OnboardingRequests = {
	signup_begin: [
		{ username: string; password: string; email: string; invite?: string },
		"signup_challenge",
		EmailChallenge,
	];
	signup_resend: [{ challenge: string }, "signup_challenge", EmailChallenge];
	signup_verify: [Code, "signup_verified", Empty];
	recovery_begin: [{ email: string }, "recovery_challenge", RecoveryChallenge];
	recovery_resend: [
		{ challenge: string },
		"recovery_challenge",
		RecoveryChallenge,
	];
	recovery_finish: [
		Code & { new_password: string },
		"password_recovered",
		Empty,
	];
	github_begin: [
		{ client_nonce: number[] },
		"github_authorize",
		{ url: string; expires_at: number },
	];
	github_exchange: [
		{ client_nonce: number[]; state: string; code: string },
		"github_verified",
		GitHubProof,
	];
};

export const onboardingOutcomes: {
	[K in keyof OnboardingRequests]: OnboardingRequests[K][1];
} = {
	signup_begin: "signup_challenge",
	signup_resend: "signup_challenge",
	signup_verify: "signup_verified",
	recovery_begin: "recovery_challenge",
	recovery_resend: "recovery_challenge",
	recovery_finish: "password_recovered",
	github_begin: "github_authorize",
	github_exchange: "github_verified",
};

export type AccountEmailCommands = {
	account_email: [Empty, "account_email", AccountEmail];
	email_bind_begin: [{ email: string }, "email_bind_challenge", EmailChallenge];
	email_bind_resend: [
		{ challenge: string },
		"email_bind_challenge",
		EmailChallenge,
	];
	email_bind_verify: [Code, "account_email", AccountEmail];
};

export type Invite = {
	id: string;
	/** Last four characters of the code. */
	hint: string;
	created_at: number;
	expires_at: number;
	redeemed_at: number | null;
};

export type InviteList = {
	allowance: number;
	available: number;
	invites: Invite[];
};

export type InviteCommands = {
	invites: [Empty, "invites", InviteList];
	invite_create: [Empty, "invite_created", { code: string; invite: Invite }];
	invite_revoke: [{ id: string }, "invites", InviteList];
};

export const inviteOutcomes: {
	[K in keyof InviteCommands]: InviteCommands[K][1];
} = {
	invites: "invites",
	invite_create: "invite_created",
	invite_revoke: "invites",
};

export const accountEmailOutcomes: {
	[K in keyof AccountEmailCommands]: AccountEmailCommands[K][1];
} = {
	account_email: "account_email",
	email_bind_begin: "email_bind_challenge",
	email_bind_resend: "email_bind_challenge",
	email_bind_verify: "account_email",
};
