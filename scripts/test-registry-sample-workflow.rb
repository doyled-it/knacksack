require "fileutils"
require "open3"
require "tmpdir"
require "yaml"

root = File.expand_path("..", __dir__)
template = File.join(root, "docs/registry-sample/.github/workflows/publish.yml")
workflow = YAML.safe_load(File.read(template))
raise "expected the sample version tag only" unless workflow.fetch("on") == {
  "push" => { "tags" => ["v0.1.0"] }
}
raise "unexpected default permissions" unless workflow.fetch("permissions") == { "contents" => "read" }
ref = workflow.fetch("env").fetch("KNACKSACK_REF")
raise "missing placeholder revision" unless ref == "0" * 40

jobs = workflow.fetch("jobs")
build = jobs.fetch("build")
publish = jobs.fetch("publish")
raise "unexpected job graph" unless jobs.keys.sort == %w[build publish] && publish["needs"] == "build"
raise "build may not request an OIDC token" if build.key?("permissions")
raise "publish job needs OIDC only at publish time" unless publish.fetch("permissions") == {
  "id-token" => "write", "contents" => "read"
}
build_steps = build.fetch("steps")
publish_steps = publish.fetch("steps")
steps = build_steps + publish_steps
pins = Dir[File.join(root, ".github/workflows/*.yml")].flat_map do |file|
  File.read(file).scan(/uses: (\S+@[a-f\d]{40})/).flatten
end
actions = steps.select { |step| step.key?("uses") }
raise "unexpected or unpinned actions" unless actions.size == 4 && actions.all? { |step| pins.include?(step.fetch("uses")) }
checkouts = actions.select { |step| step.fetch("uses").start_with?("actions/checkout@") }
raise "expected two credential-free checkouts" unless checkouts.size == 2 &&
  checkouts.all? { |step| step.dig("with", "persist-credentials") == false }
source = checkouts.first.fetch("with")
raise "expected fixed knacksack source" unless source["repository"] == "doyled-it/knacksack" &&
  source["ref"] == '${{ env.KNACKSACK_REF }}'
guard = build_steps.first
raise "validate the pin before checking out code" unless guard["name"] == "Require a pinned staging commit"
{ ref => false, "main" => false, "a" * 40 => true }.each do |revision, valid|
  output, status = Open3.capture2e({ "KNACKSACK_REF" => revision }, "bash", "-e", "-c", guard.fetch("run"))
  raise "unexpected staging revision decision: #{output}" unless status.success? == valid
end
raise "expected a locked build" unless build_steps.any? { |step| step["run"] == "cargo build --locked --bin ks" &&
  step["working-directory"] == source["path"] }
raise "keep builds out of the OIDC job" if publish_steps.any? { |step| step.fetch("run", "").include?("cargo") }
raise "use expressions in environment values only" if steps.any? { |step| step.fetch("run", "").include?('${{') }
raise "unexpected secrets reference" if File.read(template).include?("secrets.")

step = publish_steps.last
raise "wrong publish command" unless step.fetch("run").lines.last.strip == 'staging-client/ks publish --tag "$RELEASE_TAG"'
raise "wrong publish environment" unless step["env"] == {
  "KNACKSACK_REGISTRY_URL" => '${{ vars.REGISTRY_URL }}',
  "KNACKSACK_REGISTRY_ROOT_KEYS" => '${{ vars.REGISTRY_ROOT_KEYS }}',
  "KNACKSACK_REGISTRY_OIDC_AUDIENCE" => '${{ vars.REGISTRY_AUDIENCE }}',
  "RELEASE_TAG" => '${{ github.ref_name }}'
}
scratch = File.join(root, "docs/superpowers/registry-live")
FileUtils.mkdir_p(scratch)
Dir.mktmpdir("test-sample-workflow.", scratch) do |dir|
  bin = File.join(dir, "staging-client")
  Dir.mkdir(bin)
  File.write(File.join(bin, "environments.env"), "STAGING_HOST=staging.example.org\n")
  ks = File.join(bin, "ks")
  File.write(ks, "#!/bin/sh\nprintf '%s\\n' \"$*\"\n")
  File.chmod(0700, ks)
  valid = {
    "KNACKSACK_REGISTRY_URL" => "https://staging.example.org",
    "KNACKSACK_REGISTRY_ROOT_KEYS" => "test:pin",
    "KNACKSACK_REGISTRY_OIDC_AUDIENCE" => "knacksack-registry-staging",
    "RELEASE_TAG" => "v0.1.0"
  }
  {
    "KNACKSACK_REGISTRY_URL" => "https://production.example.org",
    "KNACKSACK_REGISTRY_ROOT_KEYS" => "",
    "KNACKSACK_REGISTRY_OIDC_AUDIENCE" => "knacksack-registry"
  }.each do |name, invalid|
    output, status = Open3.capture2e(valid.merge(name => invalid), "bash", "-e", "-c", step.fetch("run"), chdir: dir)
    raise "publish accepted the wrong #{name}: #{output}" unless !status.success? && output.include?("three staging registry variables")
  end
  output, status = Open3.capture2e(valid, "bash", "-e", "-c", step.fetch("run"), chdir: dir)
  raise "publish refused valid staging variables: #{output}" unless status.success? && output == "publish --tag v0.1.0\n"
end
raise "sample workflow is under the active workflow directory" if File.exist?(File.join(root, ".github/workflows/publish.yml"))
puts "Verified sample workflow YAML, build isolation, revision and staging guards"
