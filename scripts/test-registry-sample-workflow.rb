require "yaml"

root = File.expand_path("..", __dir__)
template = File.join(root, "docs/registry-sample/.github/workflows/publish.yml")
workflow = YAML.safe_load(File.read(template))
raise "expected the sample version tag only" unless workflow.fetch("on") == {
  "push" => { "tags" => ["v0.1.0"] }
}
raise "unexpected permissions" unless workflow.fetch("permissions") == {
  "id-token" => "write", "contents" => "read"
}
raise "missing placeholder revision" unless workflow.fetch("env").fetch("KNACKSACK_REF") == "0" * 40

jobs = workflow.fetch("jobs")
raise "expected a single publish job" unless jobs.size == 1
steps = jobs.fetch("publish").fetch("steps")
pins = Dir[File.join(root, ".github/workflows/*.yml")].flat_map do |file|
  File.read(file).scan(/uses: (\S+@[a-f\d]{40})/).flatten
end
checkouts = steps.select { |step| step.key?("uses") }
raise "expected two pinned, credential-free checkouts" unless checkouts.size == 2 &&
  checkouts.all? { |step| pins.include?(step.fetch("uses")) && step.dig("with", "persist-credentials") == false }
source = checkouts.last.fetch("with")
raise "expected fixed knacksack source" unless source["repository"] == "doyled-it/knacksack" &&
  source["ref"] == '${{ env.KNACKSACK_REF }}'
raise "expected a locked build" unless steps.any? { |step| step["run"] == "cargo build --locked --bin ks" &&
  step["working-directory"] == source["path"] }
raise "use expressions in environment values only" if steps.any? { |step| step.fetch("run", "").include?('${{') }
raise "unexpected secrets reference" if File.read(template).include?("secrets.")
step = steps.last
raise "wrong publish command" unless step.fetch("run").lines.last.strip == 'knacksack-source/target/debug/ks publish --tag "$RELEASE_TAG"'
raise "wrong publish environment" unless step["env"] == {
  "KNACKSACK_REGISTRY_URL" => '${{ vars.REGISTRY_URL }}',
  "KNACKSACK_REGISTRY_ROOT_KEYS" => '${{ vars.REGISTRY_ROOT_KEYS }}',
  "KNACKSACK_REGISTRY_OIDC_AUDIENCE" => '${{ vars.REGISTRY_AUDIENCE }}',
  "RELEASE_TAG" => '${{ github.ref_name }}'
}
raise "sample workflow is under the active workflow directory" if File.exist?(File.join(root, ".github/workflows/publish.yml"))
puts "Verified sample workflow YAML, tag, permissions, action pins and publish environment"
