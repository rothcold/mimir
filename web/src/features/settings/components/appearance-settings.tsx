import { useState } from "react";
import {
	RadioGroup,
	RadioGroupItem,
} from "../../../components/ui/radio-group.tsx";

export function AppearanceSettings() {
	const [theme, setTheme] = useState(
		() => document.documentElement.dataset.theme ?? "system",
	);
	return (
		<fieldset className="theme-picker">
			<legend id="browser-theme">Browser theme</legend>
			<RadioGroup
				aria-labelledby="browser-theme"
				value={theme}
				onValueChange={(choice) => {
					const { dataset } = document.documentElement;
					if (choice === "system") delete dataset.theme;
					else dataset.theme = choice;
					setTheme(choice);
					try {
						localStorage.setItem("rothcold-theme", choice);
					} catch {
						/* This page still applies the choice when storage is unavailable. */
					}
				}}
			>
				{["System", "Light", "Dark"].map((label) => (
					<RadioGroupItem key={label} value={label.toLowerCase()}>
						{label}
					</RadioGroupItem>
				))}
			</RadioGroup>
		</fieldset>
	);
}
