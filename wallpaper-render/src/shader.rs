//! Gradient pipeline and its uniform buffer.

/// Mirrors `Uniforms` in `gradient.wgsl`. WGSL aligns `vec3` to 16 bytes, so
/// the struct is 32 bytes, not 16.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Uniforms {
    time: f32,
    _align: [f32; 3],
    _pad: [f32; 3],
    _end: f32,
}

#[cfg(windows)]
pub use pipeline::GradientPipeline;

#[cfg(windows)]
mod pipeline {
    use super::Uniforms;

    pub struct GradientPipeline {
        pipeline: wgpu::RenderPipeline,
        uniforms: wgpu::Buffer,
        bind_group: wgpu::BindGroup,
    }

    impl GradientPipeline {
        pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
            let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("gradient"),
                source: wgpu::ShaderSource::Wgsl(include_str!("gradient.wgsl").into()),
            });
            let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("uniforms"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("uniforms"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<Uniforms>() as u64
                        ),
                    },
                    count: None,
                }],
            });
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("uniforms"),
                layout: &layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                }],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("gradient"),
                bind_group_layouts: &[&layout],
                push_constant_ranges: &[],
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("gradient"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: "vs",
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: "fs",
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview: None,
                cache: None,
            });
            Self {
                pipeline,
                uniforms,
                bind_group,
            }
        }

        pub fn update(&self, queue: &wgpu::Queue, time: f32) {
            let data = Uniforms {
                time,
                ..bytemuck::Zeroable::zeroed()
            };
            queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&data));
        }

        /// One pass, one fullscreen triangle.
        pub fn render(&self, encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("gradient"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A size mismatch would only show up as a validation error at runtime.
    #[test]
    fn shader_is_valid_and_uniform_sizes_match() {
        let module = naga::front::wgsl::parse_str(include_str!("gradient.wgsl")).unwrap();
        naga::valid::Validator::new(Default::default(), Default::default())
            .validate(&module)
            .unwrap();
        let span = module
            .types
            .iter()
            .find_map(|(_, t)| match (&t.name, &t.inner) {
                (Some(name), naga::TypeInner::Struct { span, .. }) if name == "Uniforms" => {
                    Some(*span)
                }
                _ => None,
            });
        assert_eq!(span, Some(std::mem::size_of::<Uniforms>() as u32));
    }
}
