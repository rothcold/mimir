import { useState } from "react";
export function AppearanceSettings() {
	const [theme, setTheme] = useState(
		() => document.documentElement.dataset.theme ?? "system",
	);
	return (
		<section className="settings-appearance" aria-labelledby="appearance">
			<h2 id="appearance" className="eyebrow">
				02 / Appearance
			</h2>
			<fieldset className="theme-picker">
				<legend>Browser theme</legend>
				{(["system", "light", "dark"] as const).map((choice) => (
					<label key={choice}>
						<input
							type="radio"
							name="theme"
							value={choice}
							checked={theme === choice}
							onChange={() => {
								const { dataset } = document.documentElement;
								if (choice === "system") delete dataset.theme;
								else dataset.theme = choice;
								setTheme(choice);
								try {
									localStorage.setItem("rothcold-theme", choice);
								} catch {
									// The choice still applies to this page when storage is unavailable.
								}
							}}
						/>
						<span>
							{choice === "system"
								? "System"
								: choice === "light"
									? "Light"
									: "Dark"}
						</span>
					</label>
				))}
			</fieldset>
		</section>
	);
}
