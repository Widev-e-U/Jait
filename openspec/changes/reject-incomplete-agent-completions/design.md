## Design

Share the existing bounded response transport and provider translation. Inspect the translated choice before extracting text for private agent completions. Reuse the runner's error path so rejected content never reaches the work result parser. Keep the existing text extraction for general completion callers.
