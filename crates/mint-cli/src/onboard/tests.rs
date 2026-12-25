#[cfg(test)]
mod tests {
    use super::super::*;

    #[test]
    fn test_wizard_initialization_defaults() {
        let config = MintConfig::default();
        let wizard = OnboardWizard::new(config);
        assert_eq!(wizard.step, OnboardStep::CoreAi);
        assert_eq!(wizard.step.index(), 0);
        assert!(!wizard.categories.is_empty());
        assert!(!wizard.services.is_empty());
        assert_eq!(wizard.gemini_model_idx, 0);
        assert_eq!(wizard.gemini_focus, 0);
    }

    #[test]
    fn test_wizard_step_transitions() {
        let config = MintConfig::default();
        let mut wizard = OnboardWizard::new(config);
        assert_eq!(wizard.step, OnboardStep::CoreAi);
        assert_eq!(wizard.step.index(), 0);

        wizard.step = OnboardStep::Services;
        assert_eq!(wizard.step, OnboardStep::Services);
        assert_eq!(wizard.step.index(), 1);

        wizard.build_config_fields();
        wizard.step = OnboardStep::Config;
        assert_eq!(wizard.step, OnboardStep::Config);
        assert_eq!(wizard.step.index(), 2);

        wizard.apply_all_to_config();
        wizard.step = OnboardStep::Summary;
        assert_eq!(wizard.step, OnboardStep::Summary);
        assert_eq!(wizard.step.index(), 3);
    }

    #[test]
    fn test_format_masked_key() {
        assert_eq!(format_masked_key(""), "none");
        assert_eq!(format_masked_key("12345"), "***");
        let masked = format_masked_key("AIzaSyD-1234567890abcdefg");
        assert!(masked.contains("...****..."));
    }

    #[test]
    fn test_service_enabling_and_config_fields() {
        let mut config = MintConfig::default();
        config.anthropic_api_key = "test-anthropic-key".to_string();
        let mut wizard = OnboardWizard::new(config);
        assert!(wizard.is_service_enabled("anthropic"));
        wizard.build_config_fields();
        assert!(!wizard.service_groups.is_empty());
        let anthropic_group = wizard
            .service_groups
            .iter()
            .find(|g| g.service_key == "anthropic")
            .expect("anthropic service group should exist");
        assert_eq!(anthropic_group.field_indices.len(), 2);

        assert!(wizard.fields.iter().any(|f| f.id == "anthropic_key"));
        assert!(wizard.fields.iter().any(|f| f.id == "anthropic_model"));
        let model_field = wizard
            .fields
            .iter()
            .find(|f| f.id == "anthropic_model")
            .unwrap();
        if let FieldType::Choice { options, .. } = &model_field.field_type {
            assert!(options.contains(&"Custom model...".to_string()));
        } else {
            panic!("anthropic_model must be FieldType::Choice");
        }
    }

    #[test]
    fn test_auth_method_cycling_and_persistence() {
        let config = MintConfig::default();
        let mut wizard = OnboardWizard::new(config);

        assert_eq!(wizard.auth_method_for("gemini"), "api_key");
        wizard.cycle_auth_method("gemini", 1);
        assert_eq!(wizard.auth_method_for("gemini"), "oauth");
        wizard.cycle_auth_method("gemini", 1);
        assert_eq!(wizard.auth_method_for("gemini"), "cli");
        wizard.cycle_auth_method("gemini", -1);
        assert_eq!(wizard.auth_method_for("gemini"), "oauth");

        wizard.cycle_auth_method("openai", 1);
        assert_eq!(wizard.auth_method_for("openai"), "cli");
        wizard.cycle_auth_method("openai", 1);
        assert_eq!(wizard.auth_method_for("openai"), "api_key");
        wizard.cycle_auth_method("openai", 1);
        assert_eq!(wizard.auth_method_for("openai"), "cli");

        wizard.cycle_auth_method("anthropic", 1);
        assert_eq!(wizard.auth_method_for("anthropic"), "cli");
        wizard.cycle_auth_method("anthropic", 1);
        assert_eq!(wizard.auth_method_for("anthropic"), "api_key");
        wizard.cycle_auth_method("anthropic", 1);
        assert_eq!(wizard.auth_method_for("anthropic"), "cli");

        wizard.apply_all_to_config();
        let out = wizard.take_config();
        assert_eq!(out.gemini_auth_method, "oauth");
        assert_eq!(out.openai_auth_method, "cli");
        assert_eq!(out.anthropic_auth_method, "cli");
    }
}
