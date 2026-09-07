    if let Ok(seed_str) = std::env::var("VISUAL_COMPARE_SEED") {
        let seed: u64 = seed_str.parse().unwrap_or(1000);
        let out_label =
            std::env::var("VISUAL_COMPARE_LABEL").unwrap_or_else(|_| "ref".to_string());
        visual_compare(seed, &out_label).await;
        return;
    }
