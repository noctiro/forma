vec4 shade(vec2 uv) {
    vec4 scene = texture(InSampler, uv);
    float scale = canvasScale();
    float d = regionDistance(logicalPosition(uv));
    vec2 gradient = vec2(dFdx(d), dFdy(d));
    float aa = max(0.5 * (abs(gradient.x) + abs(gradient.y)), 0.5 / scale);
    float shadow = 1.0 - smoothstep(0.0, 12.0, d);
    scene.rgb *= 1.0 - 0.23 * shadow * shadow;
    if (d >= aa) return scene;

    vec2 normal = gradient * inversesqrt(max(dot(gradient, gradient), 1e-8));
    float edge = smoothstep(-14.0, 0.0, d);
    vec2 refracted = uv - normal * (edge * edge * 13.0 * scale) / OutSize;
    vec3 glass = mix(texture(BlurSampler, refracted).rgb, texture(InSampler, refracted).rgb, 0.65 * edge);
    float light = pow(abs(dot(normal, vec2(-0.55, 0.835))), 4.0);
    glass = mix(glass, vec3(0.855), 0.15);
    glass *= 1.0 - 0.22 * edge;
    glass += 0.13 * light * edge;
    return vec4(mix(scene.rgb, glass, 1.0 - smoothstep(-aa, aa, d)), scene.a);
}
