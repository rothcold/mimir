// Only these verified Noise replies confirm that a different username can be tried.
export function githubUsernameCorrection(code: string, message: string) {
	if (code === "conflict" && message === "Hosted username already exists")
		return "That username is already taken. Choose another.";
	if (code === "invalid" && message === "A valid username is required")
		return "Choose a valid workspace username and try again.";
	if (code === "invalid" && message === "Usernames cannot contain @")
		return "Usernames cannot contain @. Choose another.";
}
