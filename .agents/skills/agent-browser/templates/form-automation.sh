#!/bin/bash

set -euo pipefail

FORM_URL="${1:?Usage: $0 <form-url>}"

echo "Automating form at: $FORM_URL"

agent-browser open "$FORM_URL"
agent-browser wait --load networkidle

echo "Analyzing form structure..."
agent-browser snapshot -i

echo "Form submission result:"
agent-browser get url
agent-browser snapshot -i

agent-browser screenshot /tmp/form-result.png

agent-browser close

echo "Form automation complete"
