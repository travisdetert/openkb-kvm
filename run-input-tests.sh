#!/bin/bash

# Test runner for input functionality
echo "Running input-related tests for OpenKB-KVM daemon..."

cd daemon

echo ""
echo "=== Running input type unit tests ==="
cargo test input::types::tests --lib -- --nocapture

echo ""
echo "=== Running keymap unit tests ==="
cargo test input::keymap::tests --lib -- --nocapture

echo ""
echo "=== Running input integration tests ==="
cargo test input_integration -- --nocapture

echo ""  
echo "=== Running input end-to-end tests ==="
cargo test input_e2e -- --nocapture

echo ""
echo "=== Running daemon input integration tests ==="
cargo test input_daemon_integration -- --nocapture

echo ""
echo "=== Running all input-related tests together ==="
cargo test input -- --nocapture

echo ""
echo "✅ All input tests completed!"